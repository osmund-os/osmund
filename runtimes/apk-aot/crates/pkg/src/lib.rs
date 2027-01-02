#![forbid(unsafe_code)]
//! `osmund-apk-pkg`: Pure-Rust APK archive loader, AXML manifest parser, ARSC resource pool,
//! native `.so` ABI inventory, and `osmund-abi-core::BinaryLoaderBackend` conformance.

pub mod axml;
pub mod elf;
pub mod inflate;
pub mod resources;
pub mod zip;

use osmund_abi_core::{
    detect_binary_format, AppPackageKind, BinaryLoaderBackend, GuestArch, GuestBinaryFormat,
    LoadedImageSummary,
};

pub use axml::{
    encode_axml_tree, encode_synthetic_axml_manifest, parse_arsc_string_pool, parse_axml_manifest,
    parse_axml_tree, AndroidManifest, AxmlAttrValue, AxmlNode,
};
pub use elf::{build_minimal_elf64_so, Elf64SharedLib};
pub use inflate::inflate_raw;
pub use resources::{build_synthetic_arsc, ResourceTable, ResourceValue};
pub use zip::{build_stored_zip, crc32_ieee, ZipArchive, ZipEntryInfo};

const MAX_MANIFEST_BYTES: usize = 8 * 1024 * 1024;
const MAX_DEX_BYTES: usize = 64 * 1024 * 1024;

/// High-level parsed metadata of an Android `.apk` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApkPackageInfo {
    pub manifest: AndroidManifest,
    pub dex_entries: Vec<String>,
    pub native_libs: Vec<String>,
    pub has_resources_arsc: bool,
    pub has_v2_signature_block: bool,
}

/// Inspects an `.apk` byte slice without writing anything to disk.
pub fn inspect_apk(apk_bytes: &[u8]) -> Result<ApkPackageInfo, String> {
    let archive = ZipArchive::parse(apk_bytes)?;
    let manifest_bytes = archive.read_entry("AndroidManifest.xml", MAX_MANIFEST_BYTES)?;
    let manifest = parse_axml_manifest(&manifest_bytes)?;

    let mut dex_entries = Vec::new();
    let mut native_libs = Vec::new();
    let mut has_resources_arsc = false;

    for entry in archive.entries() {
        if entry.name.ends_with(".dex") && !entry.name.contains('/') {
            dex_entries.push(entry.name.clone());
        } else if entry.name.starts_with("lib/") && entry.name.ends_with(".so") {
            native_libs.push(entry.name.clone());
        } else if entry.name == "resources.arsc" {
            has_resources_arsc = true;
        }
    }
    dex_entries.sort();
    native_libs.sort();

    if dex_entries.is_empty() {
        return Err("APK contains no classes*.dex bytecode files".into());
    }

    Ok(ApkPackageInfo {
        manifest,
        dex_entries,
        native_libs,
        has_resources_arsc,
        has_v2_signature_block: archive.has_apk_v2_sig_block(),
    })
}

/// Extracts `classes.dex` (primary DEX) bytes from an `.apk` archive.
pub fn extract_primary_dex(apk_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let archive = ZipArchive::parse(apk_bytes)?;
    archive.read_entry("classes.dex", MAX_DEX_BYTES)
}

/// Extracts all top-level `classes*.dex` payloads (multi-DEX support) sorted by entry name.
pub fn extract_all_dex(apk_bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let archive = ZipArchive::parse(apk_bytes)?;
    let mut names: Vec<String> = archive
        .entries()
        .iter()
        .filter(|e| e.name.ends_with(".dex") && !e.name.contains('/'))
        .map(|e| e.name.clone())
        .collect();
    names.sort();
    if names.is_empty() {
        return Err("APK contains no classes*.dex files".into());
    }
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let payload = archive.read_entry(&name, MAX_DEX_BYTES)?;
        out.push((name, payload));
    }
    Ok(out)
}

/// Zero-`dyn` `osmund-abi-core::BinaryLoaderBackend` implementation for Android `.apk` / `.dex`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ApkBinaryLoader;

impl BinaryLoaderBackend for ApkBinaryLoader {
    fn supported_packages(&self) -> &'static [AppPackageKind] {
        &[AppPackageKind::AndroidApk]
    }

    fn probe_image(&self, bytes: &[u8]) -> Result<LoadedImageSummary, String> {
        if let Some(GuestBinaryFormat::Dex) = detect_binary_format(bytes) {
            return Ok(LoadedImageSummary {
                format: GuestBinaryFormat::Dex,
                arch: GuestArch::DalvikBytecode,
                entry_point: 0,
                segment_count: 1,
                total_mapped_bytes: bytes.len() as u64,
            });
        }
        let info = inspect_apk(bytes)?;
        let dex = extract_primary_dex(bytes)?;
        if detect_binary_format(&dex) != Some(GuestBinaryFormat::Dex) {
            return Err("APK primary classes.dex lacks valid DEX magic".into());
        }
        Ok(LoadedImageSummary {
            format: GuestBinaryFormat::Dex,
            arch: GuestArch::DalvikBytecode,
            entry_point: 0,
            segment_count: info.dex_entries.len() + info.native_libs.len(),
            total_mapped_bytes: dex.len() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_complete_synthetic_apk_and_conforms_to_abi_core() {
        let axml = encode_synthetic_axml_manifest(
            "uk.osmund.notes",
            7,
            "2.0.0",
            "uk.osmund.notes.MainActivity",
            &["android.permission.POST_NOTIFICATIONS"],
        );
        let apk = build_stored_zip(&[
            ("AndroidManifest.xml", &axml),
            ("classes.dex", b"dex\n039\0dummy_dex_payload"),
            ("lib/arm64-v8a/libnative.so", b"\x7fELF\x02\x01"),
        ]);

        let info = inspect_apk(&apk).unwrap();
        assert_eq!(info.manifest.package_name, "uk.osmund.notes");
        assert_eq!(info.dex_entries, vec!["classes.dex"]);
        assert_eq!(info.native_libs, vec!["lib/arm64-v8a/libnative.so"]);

        let loader = ApkBinaryLoader;
        assert_eq!(loader.supported_packages(), &[AppPackageKind::AndroidApk]);
        let summary = loader.probe_image(&apk).unwrap();
        assert_eq!(summary.format, GuestBinaryFormat::Dex);
        assert_eq!(summary.arch, GuestArch::DalvikBytecode);
        assert_eq!(summary.segment_count, 2);
    }
}
