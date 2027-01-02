#![forbid(unsafe_code)]
//! Unified binary/bytecode loading and per-app sandbox contracts shared across
//! `win-aot` (`.exe`), `mac-aot` (`.app`), `apk-aot` (`.apk`), and `ios-aot` (`.ipa`).
//!
//! Zero `dyn`, zero unsafe, zero third-party crates.

use crate::{AppSandboxPolicy, GuestBinaryFormat, MemProt};

/// High-level native app package ecosystem handled by OSmund's own runtimes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppPackageKind {
    WindowsPe,
    MacOsApp,
    AndroidApk,
    IosIpa,
    LinuxElf,
}

impl AppPackageKind {
    pub const ALL: [AppPackageKind; 5] = [
        AppPackageKind::WindowsPe,
        AppPackageKind::MacOsApp,
        AppPackageKind::AndroidApk,
        AppPackageKind::IosIpa,
        AppPackageKind::LinuxElf,
    ];

    #[inline(always)]
    pub const fn file_extension(self) -> &'static str {
        match self {
            Self::WindowsPe => "exe",
            Self::MacOsApp => "app",
            Self::AndroidApk => "apk",
            Self::IosIpa => "ipa",
            Self::LinuxElf => "elf",
        }
    }

    #[inline(always)]
    pub const fn runtime_name(self) -> &'static str {
        match self {
            Self::WindowsPe => "win-aot",
            Self::MacOsApp => "mac-aot",
            Self::AndroidApk => "apk-aot",
            Self::IosIpa => "ios-aot",
            Self::LinuxElf => "native-elf",
        }
    }

    #[inline(always)]
    pub const fn primary_binary_format(self) -> GuestBinaryFormat {
        match self {
            Self::WindowsPe => GuestBinaryFormat::Pe32Plus,
            Self::MacOsApp | Self::IosIpa => GuestBinaryFormat::MachO,
            Self::AndroidApk => GuestBinaryFormat::Dex,
            Self::LinuxElf => GuestBinaryFormat::Elf64,
        }
    }
}

/// Guest instruction set or bytecode architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuestArch {
    X86_64,
    Aarch64,
    DalvikBytecode,
}

/// Host operating system and CPU architecture executing an OSmund runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostPlatform {
    LinuxX86_64,
    LinuxAarch64,
    MobileAarch64,
    WindowsX86_64,
    WindowsAarch64,
}

impl HostPlatform {
    /// Returns the compile-time host platform (desktop Linux/Windows).
    #[inline(always)]
    pub const fn current() -> Self {
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        {
            Self::WindowsAarch64
        }
        #[cfg(all(target_os = "windows", not(target_arch = "aarch64")))]
        {
            Self::WindowsX86_64
        }
        #[cfg(all(not(target_os = "windows"), target_arch = "aarch64"))]
        {
            Self::LinuxAarch64
        }
        #[cfg(all(not(target_os = "windows"), not(target_arch = "aarch64")))]
        {
            Self::LinuxX86_64
        }
    }

    /// Returns `true` if `guest` requires AOT instruction translation or bytecode compilation
    /// on this host rather than direct native CPU execution.
    #[inline(always)]
    pub const fn requires_aot_translation(self, guest: GuestArch) -> bool {
        match (self, guest) {
            (_, GuestArch::DalvikBytecode) => true,
            (Self::LinuxX86_64 | Self::WindowsX86_64, GuestArch::X86_64) => false,
            (Self::LinuxAarch64 | Self::MobileAarch64 | Self::WindowsAarch64, GuestArch::Aarch64) => {
                false
            }
            _ => true,
        }
    }
}

/// W^X-enforced virtual memory segment descriptor produced by a binary/bytecode loader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SegmentMapping {
    pub vaddr: u64,
    pub size: u64,
    pub file_offset: u64,
    pub prot: MemProt,
}

impl SegmentMapping {
    #[inline(always)]
    pub const fn is_valid(self) -> bool {
        self.size > 0
            && self.vaddr.checked_add(self.size).is_some()
            && self.file_offset.checked_add(self.size).is_some()
            && self.prot.is_wx_compliant()
    }
}

/// Summary of a parsed guest binary or bytecode image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoadedImageSummary {
    pub format: GuestBinaryFormat,
    pub arch: GuestArch,
    pub entry_point: u64,
    pub segment_count: usize,
    pub total_mapped_bytes: u64,
}

/// Detects the binary/bytecode format from the leading magic bytes.
#[inline]
pub fn detect_binary_format(bytes: &[u8]) -> Option<GuestBinaryFormat> {
    if bytes.len() >= 8 && &bytes[0..4] == b"dex\n" && bytes[7] == 0 {
        return Some(GuestBinaryFormat::Dex);
    }
    if bytes.len() >= 4 {
        let m = &bytes[0..4];
        if m == b"\x7fELF" {
            return Some(GuestBinaryFormat::Elf64);
        }
        // Mach-O 64-bit (LE/BE) and Universal Fat (LE/BE)
        if m == [0xCF, 0xFA, 0xED, 0xFE]
            || m == [0xFE, 0xED, 0xFA, 0xCF]
            || m == [0xCA, 0xFE, 0xBA, 0xBE]
            || m == [0xBE, 0xBA, 0xFE, 0xCA]
        {
            return Some(GuestBinaryFormat::MachO);
        }
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"MZ" {
        return Some(GuestBinaryFormat::Pe32Plus);
    }
    None
}

/// Zero-`dyn` binary/bytecode loader contract implemented per runtime (`win-aot`, `mac-aot`, `apk-aot`, `ios-aot`).
pub trait BinaryLoaderBackend {
    fn supported_packages(&self) -> &'static [AppPackageKind];
    fn probe_image(&self, bytes: &[u8]) -> Result<LoadedImageSummary, String>;
}

/// Concrete per-app sandbox profile pairing `AppSandboxPolicy` with resource and storage jails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxProfile {
    pub app_id: String,
    pub package_kind: AppPackageKind,
    pub policy: AppSandboxPolicy,
    pub storage_root: String,
    pub max_memory_mb: u32,
    pub max_open_fds: u32,
}

impl SandboxProfile {
    pub fn strict_for_package(
        app_id: impl Into<String>,
        package_kind: AppPackageKind,
        storage_root: impl Into<String>,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            package_kind,
            policy: AppSandboxPolicy::strict_default(),
            storage_root: storage_root.into(),
            max_memory_mb: 2048,
            max_open_fds: 512,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.app_id.trim().is_empty()
            || self.app_id.contains('\0')
            || self.app_id.contains('/')
            || self.app_id.contains('\\')
            || self.app_id.contains("..")
        {
            return Err("invalid sandbox app_id".into());
        }
        if self.storage_root.trim().is_empty()
            || self.storage_root.contains('\0')
            || self.storage_root.split(['/', '\\']).any(|s| s == "..")
        {
            return Err("invalid sandbox storage_root".into());
        }
        if !self.policy.is_ce_plus_compliant() {
            return Err("sandbox policy must enforce W^X and zero telemetry".into());
        }
        if self.max_memory_mb < 64 || self.max_open_fds < 16 {
            return Err("sandbox resource limits below minimum operational floor".into());
        }
        Ok(())
    }
}

/// Zero-`dyn` host sandbox isolation backend (Linux bwrap/seccomp/cgroup, Windows JobObject/AppContainer, Mobile).
pub trait SandboxBackend {
    fn backend_name(&self) -> &'static str;
    fn apply_profile(&self, profile: &SandboxProfile) -> Result<u64, String>;
    fn release_sandbox(&self, sandbox_id: u64) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_magic_detection_covers_all_four_ecosystems() {
        assert_eq!(
            detect_binary_format(b"dex\n039\0extra"),
            Some(GuestBinaryFormat::Dex)
        );
        assert_eq!(
            detect_binary_format(&[0xCF, 0xFA, 0xED, 0xFE, 0, 0]),
            Some(GuestBinaryFormat::MachO)
        );
        assert_eq!(
            detect_binary_format(&[0xCA, 0xFE, 0xBA, 0xBE]),
            Some(GuestBinaryFormat::MachO)
        );
        assert_eq!(
            detect_binary_format(b"MZ\x90\x00"),
            Some(GuestBinaryFormat::Pe32Plus)
        );
        assert_eq!(
            detect_binary_format(b"\x7fELF\x02\x01"),
            Some(GuestBinaryFormat::Elf64)
        );
        assert_eq!(detect_binary_format(b"nope"), None);
    }

    #[test]
    fn host_platform_translation_matrix_is_accurate() {
        assert!(!HostPlatform::MobileAarch64.requires_aot_translation(GuestArch::Aarch64));
        assert!(HostPlatform::MobileAarch64.requires_aot_translation(GuestArch::X86_64));
        assert!(HostPlatform::MobileAarch64.requires_aot_translation(GuestArch::DalvikBytecode));
        assert!(!HostPlatform::LinuxX86_64.requires_aot_translation(GuestArch::X86_64));
        assert!(HostPlatform::LinuxX86_64.requires_aot_translation(GuestArch::Aarch64));
        assert!(!HostPlatform::WindowsX86_64.requires_aot_translation(GuestArch::X86_64));
        assert!(!HostPlatform::WindowsAarch64.requires_aot_translation(GuestArch::Aarch64));
    }

    #[test]
    fn sandbox_profile_and_segment_mapping_enforce_invariants() {
        let seg = SegmentMapping {
            vaddr: 0x1000_0000,
            size: 0x4000,
            file_offset: 0,
            prot: MemProt::ReadExec,
        };
        assert!(seg.is_valid());

        let bad_seg = SegmentMapping {
            vaddr: u64::MAX,
            size: 16,
            file_offset: 0,
            prot: MemProt::Read,
        };
        assert!(!bad_seg.is_valid());

        let profile = SandboxProfile::strict_for_package(
            "uk.osmund.sample",
            AppPackageKind::AndroidApk,
            "/var/lib/osmund/apps/uk.osmund.sample",
        );
        assert!(profile.validate().is_ok());

        let bad_profile = SandboxProfile::strict_for_package(
            "../escape",
            AppPackageKind::IosIpa,
            "/var/lib/osmund/apps/x",
        );
        assert!(bad_profile.validate().is_err());
    }
}
