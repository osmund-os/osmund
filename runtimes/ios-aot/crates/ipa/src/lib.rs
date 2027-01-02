#![forbid(unsafe_code)]
//! `osmund-ios-ipa`: Pure-Rust `.ipa` unpacker, `Info.plist` parser, and Mach-O ARM64
//! executable loader powered directly by `runtimes/mac-aot`'s `obuntu-macho` crate.
//!
//! Zero `dyn`, zero unsafe, zero third-party crates. FairPlay DRM binaries are refused
//! fail-closed (never bypassed).

use std::fs;
use std::path::{Path, PathBuf};

use obuntu_macho::assets::{inspect_app_bundle, BundleInspection};
use obuntu_macho::plist::parse_plist;
use obuntu_macho::{Arch, MachOImage};
use osmund_abi_core::{
    AppPackageKind, BinaryLoaderBackend, GuestArch, GuestBinaryFormat, LoadedImageSummary,
};
use osmund_apk_pkg::{build_stored_zip, ZipArchive};

const MAX_PLIST_BYTES: usize = 4 * 1024 * 1024;
const MAX_MACHO_BYTES: usize = 128 * 1024 * 1024;

/// Parsed metadata of an iOS `.ipa` bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpaBundleInfo {
    pub app_dir: String,
    pub bundle_id: String,
    pub display_name: String,
    pub executable_name: String,
    pub bundle_version: String,
    pub min_ios_version: Option<String>,
    pub arch: GuestArch,
    pub segment_count: usize,
    pub dylib_deps: Vec<String>,
    pub embedded_frameworks: Vec<String>,
    pub has_assets_car: bool,
}

/// Inspects an `.ipa` byte slice: unpacks `Payload/*.app/Info.plist`, parses the Mach-O
/// executable via `obuntu-macho`, and refuses FairPlay-encrypted binaries.
pub fn inspect_ipa(ipa_bytes: &[u8]) -> Result<IpaBundleInfo, String> {
    let archive = ZipArchive::parse(ipa_bytes)?;

    // Locate `Payload/<App>.app/Info.plist`
    let info_entry = archive
        .entries()
        .iter()
        .find(|e| {
            e.name.starts_with("Payload/")
                && e.name.ends_with(".app/Info.plist")
                && e.name.matches('/').count() == 2
        })
        .ok_or_else(|| "IPA missing Payload/*.app/Info.plist".to_string())?;

    let app_dir = info_entry
        .name
        .strip_suffix("Info.plist")
        .ok_or("invalid Info.plist path")?
        .to_string();

    let plist_bytes = archive.read_entry(&info_entry.name, MAX_PLIST_BYTES)?;
    let plist = parse_plist(&plist_bytes).map_err(|e| format!("Info.plist parse error: {e}"))?;

    let bundle_id = plist
        .get_str("CFBundleIdentifier")
        .ok_or("Info.plist missing CFBundleIdentifier")?
        .to_string();
    let executable_name = plist
        .get_str("CFBundleExecutable")
        .ok_or("Info.plist missing CFBundleExecutable")?
        .to_string();
    let display_name = plist
        .get_str("CFBundleDisplayName")
        .or_else(|| plist.get_str("CFBundleName"))
        .unwrap_or(&executable_name)
        .to_string();
    let bundle_version = plist
        .get_str("CFBundleShortVersionString")
        .or_else(|| plist.get_str("CFBundleVersion"))
        .unwrap_or("1.0")
        .to_string();
    let min_ios_version = plist.get_str("MinimumOSVersion").map(str::to_string);

    let exec_path = format!("{app_dir}{executable_name}");
    let macho_bytes = archive.read_entry(&exec_path, MAX_MACHO_BYTES)?;
    let image =
        MachOImage::parse(&macho_bytes).map_err(|e| format!("Mach-O parse error: {e}"))?;

    if let Some(enc) = &image.encryption_info {
        if enc.cryptid != 0 {
            return Err(format!(
                "FairPlay-encrypted iOS binary refused (cryptid={})",
                enc.cryptid
            ));
        }
    }

    let arch = match image.arch {
        Arch::Arm64 => GuestArch::Aarch64,
        Arch::X86_64 => GuestArch::X86_64,
    };

    let frameworks_prefix = format!("{app_dir}Frameworks/");
    let mut embedded_frameworks = Vec::new();
    let mut has_assets_car = false;
    for entry in archive.entries() {
        if entry.name.starts_with(&frameworks_prefix) && entry.name.ends_with(".framework/") {
            embedded_frameworks.push(entry.name.clone());
        } else if entry.name == format!("{app_dir}Assets.car") {
            has_assets_car = true;
        }
    }
    embedded_frameworks.sort();

    let dylib_deps = image.dylibs.iter().map(|d| d.path.clone()).collect();

    Ok(IpaBundleInfo {
        app_dir,
        bundle_id,
        display_name,
        executable_name,
        bundle_version,
        min_ios_version,
        arch,
        segment_count: image.segments.len(),
        dylib_deps,
        embedded_frameworks,
        has_assets_car,
    })
}

/// Zero-`dyn` `osmund-abi-core::BinaryLoaderBackend` implementation for iOS `.ipa` / ARM64 Mach-O.
#[derive(Debug, Clone, Copy, Default)]
pub struct IpaBinaryLoader;

impl BinaryLoaderBackend for IpaBinaryLoader {
    fn supported_packages(&self) -> &'static [AppPackageKind] {
        &[AppPackageKind::IosIpa]
    }

    fn probe_image(&self, bytes: &[u8]) -> Result<LoadedImageSummary, String> {
        if let Ok(image) = MachOImage::parse(bytes) {
            let arch = match image.arch {
                Arch::Arm64 => GuestArch::Aarch64,
                Arch::X86_64 => GuestArch::X86_64,
            };
            return Ok(LoadedImageSummary {
                format: GuestBinaryFormat::MachO,
                arch,
                entry_point: image.entry_va.or(image.entryoff).unwrap_or(0),
                segment_count: image.segments.len(),
                total_mapped_bytes: bytes.len() as u64,
            });
        }
        let info = inspect_ipa(bytes)?;
        Ok(LoadedImageSummary {
            format: GuestBinaryFormat::MachO,
            arch: info.arch,
            entry_point: 0,
            segment_count: info.segment_count,
            total_mapped_bytes: bytes.len() as u64,
        })
    }
}

/// Builds a minimal valid unencrypted ARM64 Mach-O 64-bit executable with a `__TEXT` segment
/// (used by tests and self-test verification).
pub fn build_minimal_arm64_macho() -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    // mach_header_64 (32 bytes)
    out.extend_from_slice(&0xFEED_FACFu32.to_le_bytes()); // MH_MAGIC_64
    out.extend_from_slice(&0x0100_000Cu32.to_le_bytes()); // CPU_TYPE_ARM64
    out.extend_from_slice(&0u32.to_le_bytes()); // CPU_SUBTYPE_ARM64_ALL
    out.extend_from_slice(&2u32.to_le_bytes()); // MH_EXECUTE
    out.extend_from_slice(&1u32.to_le_bytes()); // ncmds = 1 (LC_SEGMENT_64)
    out.extend_from_slice(&72u32.to_le_bytes()); // sizeofcmds = 72
    out.extend_from_slice(&0x0020_0001u32.to_le_bytes()); // MH_NOUNDEFS | MH_PIE
    out.extend_from_slice(&0u32.to_le_bytes()); // reserved

    // LC_SEGMENT_64 (72 bytes, 0 sections)
    out.extend_from_slice(&0x19u32.to_le_bytes()); // LC_SEGMENT_64
    out.extend_from_slice(&72u32.to_le_bytes()); // cmdsize
    let mut segname = [0u8; 16];
    segname[..6].copy_from_slice(b"__TEXT");
    out.extend_from_slice(&segname);
    out.extend_from_slice(&0x1_0000_0000u64.to_le_bytes()); // vmaddr
    out.extend_from_slice(&0x4000u64.to_le_bytes()); // vmsize
    out.extend_from_slice(&0u64.to_le_bytes()); // fileoff
    out.extend_from_slice(&104u64.to_le_bytes()); // filesize
    out.extend_from_slice(&5u32.to_le_bytes()); // maxprot = R|X
    out.extend_from_slice(&5u32.to_le_bytes()); // initprot = R|X
    out.extend_from_slice(&0u32.to_le_bytes()); // nsects
    out.extend_from_slice(&0u32.to_le_bytes()); // flags
    out
}

/// Builds a synthetic valid `.ipa` archive in memory for testing.
pub fn build_synthetic_ipa(bundle_id: &str, app_name: &str) -> Vec<u8> {
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key>
    <string>{bundle_id}</string>
    <key>CFBundleDisplayName</key>
    <string>{app_name}</string>
    <key>CFBundleExecutable</key>
    <string>{app_name}</string>
    <key>CFBundleShortVersionString</key>
    <string>1.2.0</string>
    <key>MinimumOSVersion</key>
    <string>16.0</string>
</dict>
</plist>"#
    );
    let macho = build_minimal_arm64_macho();
    let plist_path = format!("Payload/{app_name}.app/Info.plist");
    let exec_path = format!("Payload/{app_name}.app/{app_name}");
    build_stored_zip(&[
        (&plist_path, plist.as_bytes()),
        (&exec_path, &macho),
    ])
}

/// Extracts an `.ipa` archive into `dest_dir` (rejecting any unsafe paths) and inspects
/// the resulting `Payload/*.app` bundle via `mac-aot`'s `obuntu_macho::assets::inspect_app_bundle`.
pub fn extract_and_inspect_ipa_bundle(
    ipa_bytes: &[u8],
    dest_dir: &Path,
) -> Result<(PathBuf, BundleInspection), String> {
    let archive = ZipArchive::parse(ipa_bytes)?;
    let info_entry = archive
        .entries()
        .iter()
        .find(|e| {
            e.name.starts_with("Payload/")
                && e.name.ends_with(".app/Info.plist")
                && e.name.matches('/').count() == 2
        })
        .ok_or_else(|| "IPA missing Payload/*.app/Info.plist".to_string())?;
    let app_dir_rel = info_entry
        .name
        .strip_suffix("Info.plist")
        .ok_or("invalid Info.plist path")?
        .trim_end_matches('/')
        .to_string();

    for entry in archive.entries() {
        if entry.name.ends_with('/') {
            fs::create_dir_all(dest_dir.join(&entry.name))
                .map_err(|e| format!("failed to create dir '{}': {e}", entry.name))?;
            continue;
        }
        let target = dest_dir.join(&entry.name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create parent dir for '{}': {e}", entry.name))?;
        }
        let payload = archive.read_entry_info(entry, MAX_MACHO_BYTES)?;
        fs::write(&target, &payload)
            .map_err(|e| format!("failed to write '{}': {e}", entry.name))?;
    }

    let app_bundle_path = dest_dir.join(app_dir_rel);
    let inspection = inspect_app_bundle(&app_bundle_path)
        .map_err(|e| format!("obuntu-macho inspect_app_bundle failed: {e}"))?;
    Ok((app_bundle_path, inspection))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_synthetic_ipa_with_mac_aot_macho_parser_and_conforms_to_abi_core() {
        let ipa = build_synthetic_ipa("uk.osmund.weather", "OsmundWeather");
        let info = inspect_ipa(&ipa).unwrap();
        assert_eq!(info.bundle_id, "uk.osmund.weather");
        assert_eq!(info.display_name, "OsmundWeather");
        assert_eq!(info.executable_name, "OsmundWeather");
        assert_eq!(info.bundle_version, "1.2.0");
        assert_eq!(info.min_ios_version.as_deref(), Some("16.0"));
        assert_eq!(info.arch, GuestArch::Aarch64);
        assert_eq!(info.segment_count, 1);

        let loader = IpaBinaryLoader;
        assert_eq!(loader.supported_packages(), &[AppPackageKind::IosIpa]);
        let summary = loader.probe_image(&ipa).unwrap();
        assert_eq!(summary.format, GuestBinaryFormat::MachO);
        assert_eq!(summary.arch, GuestArch::Aarch64);

        let tmp = std::env::temp_dir().join(format!("osmund-ios-ipa-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let (app_dir, bundle) = extract_and_inspect_ipa_bundle(&ipa, &tmp).unwrap();
        assert!(app_dir.join("Info.plist").is_file());
        assert!(bundle.is_ios);
        assert_eq!(bundle.bundle_id, "uk.osmund.weather");
        assert_eq!(bundle.executable_name, "OsmundWeather");
        let _ = fs::remove_dir_all(&tmp);
    }
}
