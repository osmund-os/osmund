//! Pure-Rust zero-dependency iOS `.ipa` ZIP archive writer (`Payload/<AppName>.app/...`).
//!
//! Uses `crate::deflate::{crc32, deflate_compress}` to produce standard RFC 1951 DEFLATE-compressed
//! ZIP archives with Unix executable mode bits (`0o100755`) on the Mach-O binary so the resulting
//! `.ipa` runs natively under `obuntu-mac-aot exec <App.ipa>` and `runtimes/ios-aot` on Linux,
//! Windows 11, and OSmund Mobile.

use crate::deflate::{crc32, deflate_compress};
use std::fs;
use std::path::Path;

/// Configuration for generating an iOS `.ipa` package.
#[derive(Debug, Clone)]
pub struct IpaOptions {
    pub app_name: String,
    pub bundle_id: String,
    pub short_version: String,
    pub version: String,
    pub min_ios: String,
}

impl IpaOptions {
    pub fn new(
        app_name: impl Into<String>,
        bundle_id: impl Into<String>,
        short_version: impl Into<String>,
    ) -> Self {
        Self {
            app_name: app_name.into(),
            bundle_id: bundle_id.into(),
            short_version: short_version.into(),
            version: "1".to_string(),
            min_ios: "16.0".to_string(),
        }
    }
}

struct ZipEntry {
    name: String,
    data: Vec<u8>,
    unix_mode: u32,
}

fn build_ios_info_plist(opts: &IpaOptions) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>{name}</string>
    <key>CFBundleExecutable</key>
    <string>{name}</string>
    <key>CFBundleIdentifier</key>
    <string>{bid}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>{name}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{short_ver}</string>
    <key>CFBundleVersion</key>
    <string>{ver}</string>
    <key>LSRequiresIPhoneOS</key>
    <true/>
    <key>MinimumOSVersion</key>
    <string>{min_ios}</string>
    <key>UIDeviceFamily</key>
    <array>
        <integer>1</integer>
        <integer>2</integer>
    </array>
</dict>
</plist>
"#,
        name = opts.app_name,
        bid = opts.bundle_id,
        short_ver = opts.short_version,
        ver = opts.version,
        min_ios = opts.min_ios,
    )
}

fn write_zip_archive(entries: &[ZipEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central_dir = Vec::new();

    for entry in entries {
        let local_offset = out.len() as u32;
        let name_bytes = entry.name.as_bytes();
        let uncomp_len = entry.data.len() as u32;
        let crc = crc32(&entry.data);
        let deflated = deflate_compress(&entry.data);
        let (method, payload): (u16, &[u8]) = if deflated.len() < entry.data.len() {
            (8u16, &deflated) // DEFLATE
        } else {
            (0u16, &entry.data) // STORE
        };
        let comp_len = payload.len() as u32;

        // Local file header (PK\x03\x04)
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        out.extend_from_slice(&0u16.to_le_bytes()); // general purpose flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date (2022-01-01)
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(payload);

        // Central directory file header (PK\x01\x02)
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes()); // Unix + v2.0
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&method.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0x5421u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&comp_len.to_le_bytes());
        central_dir.extend_from_slice(&uncomp_len.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&(entry.unix_mode << 16).to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    out.extend_from_slice(&central_dir);

    // End of Central Directory record (PK\x05\x06)
    let count = entries.len() as u16;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk
    out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    out
}

fn collect_resources(dir: &Path, prefix: &str, out: &mut Vec<ZipEntry>) -> Result<(), String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok(());
    };
    let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let rel = format!("{prefix}/{name}");
        if p.is_dir() {
            collect_resources(&p, &rel, out)?;
        } else if p.is_file() {
            let data = fs::read(&p)
                .map_err(|e| format!("failed to read resource {}: {e}", p.display()))?;
            out.push(ZipEntry {
                name: rel,
                data,
                unix_mode: 0o100_644,
            });
        }
    }
    Ok(())
}

/// Packages a signed Mach-O binary (and optional `.app` resources) into an iOS `.ipa` ZIP archive.
pub fn create_ipa_from_app(
    app_dir: &Path,
    executable_path: &Path,
    ipa_out: &Path,
    opts: &IpaOptions,
) -> Result<(), String> {
    let bin_bytes = fs::read(executable_path)
        .map_err(|e| format!("failed to read executable {}: {e}", executable_path.display()))?;
    let plist_bytes = build_ios_info_plist(opts).into_bytes();

    let app_prefix = format!("Payload/{}.app", opts.app_name);
    let mut entries = vec![
        ZipEntry {
            name: format!("{app_prefix}/Info.plist"),
            data: plist_bytes,
            unix_mode: 0o100_644,
        },
        ZipEntry {
            name: format!("{app_prefix}/{}", opts.app_name),
            data: bin_bytes,
            unix_mode: 0o100_755,
        },
    ];

    let res_dir = app_dir.join("Contents").join("Resources");
    if res_dir.is_dir() {
        collect_resources(&res_dir, &app_prefix, &mut entries)?;
    }

    let zip_bytes = write_zip_archive(&entries);
    if let Some(parent) = ipa_out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(ipa_out, zip_bytes)
        .map_err(|e| format!("failed to write {}: {e}", ipa_out.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipa_writer_creates_valid_deflated_zip_payload() {
        let dir = std::env::temp_dir().join(format!(
            "osmund-ipa-writer-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let app_dir = dir.join("Demo.app");
        fs::create_dir_all(app_dir.join("Contents/MacOS")).unwrap();
        let exe = app_dir.join("Contents/MacOS/Demo");
        fs::write(&exe, b"\xCF\xFA\xED\xFEosmund-macho-payload-repeated-repeated-repeated").unwrap();

        let ipa_path = dir.join("Demo.ipa");
        let opts = IpaOptions::new("Demo", "uk.osmund.demo", "1.0.0");
        create_ipa_from_app(&app_dir, &exe, &ipa_path, &opts).unwrap();

        let bytes = fs::read(&ipa_path).unwrap();
        assert_eq!(&bytes[0..4], b"PK\x03\x04");
        assert!(bytes.windows(4).any(|w| w == b"PK\x05\x06"));
        let as_str = String::from_utf8_lossy(&bytes);
        assert!(as_str.contains("Payload/Demo.app/Info.plist"));
        assert!(as_str.contains("Payload/Demo.app/Demo"));

        let _ = fs::remove_dir_all(&dir);
    }
}
