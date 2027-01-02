//! Unified macOS package format detector, extractor (`.dmg`, `.pkg`, `.zip`, `.tar.*`, `.app`,
//! universal Mach-O), and Homebrew (`brew` / Cask & Formula) resolver for Obuntu's install-time AOT pipeline.

pub mod apfs;
pub mod archive;
pub mod brew;
pub mod compress;
pub mod decmpfs;
mod deflate_fallback;
pub mod dmg;
pub mod hfs;
pub mod lzfse;
pub mod pkg;
pub mod store;

use obuntu_macho::fat::parse_slices;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageFormat {
    AppBundle,
    Ipa,
    MachO,
    Dmg,
    Pkg,
    Zip,
    Tar,
    Unknown,
}

impl PackageFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppBundle => "app-bundle",
            Self::Ipa => "ipa",
            Self::MachO => "mach-o",
            Self::Dmg => "dmg",
            Self::Pkg => "pkg",
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExtractedPayload {
    pub format: PackageFormat,
    pub staging_dir: PathBuf,
    pub discovered_apps: Vec<PathBuf>,
    pub discovered_machos: Vec<PathBuf>,
}

/// Safely join an archive member path inside `root`, rejecting directory traversal (`..`).
pub fn safe_join(root: &Path, member: &str) -> Result<PathBuf, String> {
    let mut p = root.to_path_buf();
    for comp in Path::new(member).components() {
        match comp {
            Component::Normal(seg) => p.push(seg),
            Component::CurDir | Component::RootDir => {}
            _ => return Err(format!("refusing unsafe archive path: {member}")),
        }
    }
    Ok(p)
}

/// Portable positional `read_exact_at` across Unix (`pread`) and Windows (`seek_read`).
pub(crate) fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut buf = buf;
        let mut offset = offset;
        while !buf.is_empty() {
            let n = file.seek_read(buf, offset)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            offset += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }
}

/// Write a file, directory, or symlink entry safely under `root`.
pub fn safe_write_entry(root: &Path, member: &str, mode: u32, body: &[u8]) -> Result<(), String> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt};
    #[cfg(all(unix, target_arch = "aarch64"))]
    const O_NOFOLLOW: i32 = 0o100000;
    #[cfg(all(unix, not(target_arch = "aarch64")))]
    const O_NOFOLLOW: i32 = 0o400000;

    let dest = safe_join(root, member)?;
    // A link from the package must not lead a later file out of `root`.
    let mut up = dest.parent();
    while let Some(dir) = up.filter(|d| *d != root && d.starts_with(root)) {
        if fs::symlink_metadata(dir).is_ok_and(|m| m.is_symlink()) {
            return Err(format!("refusing to write through a link: {member}"));
        }
        up = dir.parent();
    }
    match mode & 0o170000 {
        0o040000 => {
            if fs::symlink_metadata(&dest).is_ok_and(|m| m.is_symlink()) {
                return Err(format!("refusing to write through a link: {member}"));
            }
            fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        }
        0o120000 => {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if fs::symlink_metadata(&dest).is_err() {
                let target = String::from_utf8_lossy(body);
                #[cfg(unix)]
                symlink(target.as_ref(), &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
                #[cfg(windows)]
                {
                    let target_path = Path::new(target.as_ref());
                    let link_res = if target_path.is_dir() {
                        std::os::windows::fs::symlink_dir(target_path, &dest)
                    } else {
                        std::os::windows::fs::symlink_file(target_path, &dest)
                    };
                    if link_res.is_err() {
                        // Unprivileged Windows accounts without Developer Mode cannot create NTFS symlinks;
                        // record the link target cleanly as a file so archive extraction still succeeds
                        // without ever writing outside `root`.
                        let _ = fs::write(&dest, target.as_bytes());
                    }
                }
            }
        }
        _ => {
            if fs::symlink_metadata(&dest).is_ok_and(|m| m.is_symlink()) {
                return Err(format!("refusing to write through a link: {member}"));
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            opts.custom_flags(O_NOFOLLOW);
            let mut file = opts
                .open(&dest)
                .map_err(|e| format!("{}: {e}", dest.display()))?;
            file.write_all(body).map_err(|e| format!("{}: {e}", dest.display()))?;
            #[cfg(unix)]
            {
                let perms = fs::Permissions::from_mode((mode & 0o755) | 0o600);
                let _ = file.set_permissions(perms);
            }
        }
    }
    Ok(())
}

/// Auto-detect macOS distribution format from magic bytes + path structure (never guessing by extension alone).
pub fn detect_format(path: &Path) -> PackageFormat {
    if path.is_dir() {
        if path.join("Contents").join("Info.plist").is_file()
            || (path.extension().and_then(|e| e.to_str()) == Some("app")
                && path.join("Info.plist").is_file())
        {
            return PackageFormat::AppBundle;
        }
        return PackageFormat::Unknown;
    }
    let Ok(mut f) = File::open(path) else {
        return PackageFormat::Unknown;
    };
    // A disk image is known by its last 512 bytes. It starts with its first compressed piece, which
    // looks like a compressed archive, so this comes first.
    if f.seek(SeekFrom::End(-512)).is_ok() {
        let mut tail = [0u8; 4];
        if f.read_exact(&mut tail).is_ok() && &tail == b"koly" {
            return PackageFormat::Dmg;
        }
    }
    if f.rewind().is_err() {
        return PackageFormat::Unknown;
    }
    let mut head = [0u8; 512];
    let n = f.read(&mut head).unwrap_or(0);
    if n >= 4 {
        if &head[0..4] == b"xar!" {
            return PackageFormat::Pkg;
        }
        if &head[0..4] == b"PK\x03\x04" {
            if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.eq_ignore_ascii_case("ipa"))
                .unwrap_or(false)
            {
                return PackageFormat::Ipa;
            }
            return PackageFormat::Zip;
        }
        // Check Mach-O / Fat Universal magic
        let magic_be = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let magic_le = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        if magic_le == 0xfeed_facf || magic_be == 0xcafe_babe || magic_be == 0xcafe_babf {
            if let Ok(all) = fs::read(path) {
                if parse_slices(&all).is_ok() {
                    return PackageFormat::MachO;
                }
            }
        }
        // Compressed tar or uncompressed ustar tar
        if head.starts_with(&[0x1f, 0x8b])
            || head.starts_with(b"BZh")
            || head.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0])
            || head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
            || (n >= 263 && &head[257..262] == b"ustar")
        {
            return PackageFormat::Tar;
        }
    }
    // Fallback check for extension `.dmg` raw HFS+/APFS
    if path.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("dmg")).unwrap_or(false) {
        return PackageFormat::Dmg;
    }
    PackageFormat::Unknown
}

/// Extract any supported macOS distribution format into `staging_dir` and discover all `.app` bundles
/// and standalone Mach-O executables ready for install-time AOT compilation.
pub fn extract_package(input: &Path, staging_dir: &Path) -> Result<ExtractedPayload, String> {
    let format = detect_format(input);
    match format {
        PackageFormat::AppBundle => Ok(ExtractedPayload {
            format,
            staging_dir: input.to_path_buf(),
            discovered_apps: vec![input.to_path_buf()],
            discovered_machos: Vec::new(),
        }),
        PackageFormat::MachO => Ok(ExtractedPayload {
            format,
            staging_dir: input.parent().unwrap_or(Path::new(".")).to_path_buf(),
            discovered_apps: Vec::new(),
            discovered_machos: vec![input.to_path_buf()],
        }),
        PackageFormat::Dmg => {
            dmg::extract_dmg(input, staging_dir)?;
            let (apps, machos) = discover_or_unpack_nested_pkgs(staging_dir);
            Ok(ExtractedPayload {
                format,
                staging_dir: staging_dir.to_path_buf(),
                discovered_apps: apps,
                discovered_machos: machos,
            })
        }
        PackageFormat::Pkg => {
            pkg::extract_pkg(input, staging_dir)?;
            let (apps, machos) = discover_targets(staging_dir);
            Ok(ExtractedPayload {
                format,
                staging_dir: staging_dir.to_path_buf(),
                discovered_apps: apps,
                discovered_machos: machos,
            })
        }
        PackageFormat::Ipa => {
            archive::extract_zip(input, staging_dir)?;
            let (apps, machos) = discover_targets(staging_dir);
            Ok(ExtractedPayload {
                format,
                staging_dir: staging_dir.to_path_buf(),
                discovered_apps: apps,
                discovered_machos: machos,
            })
        }
        PackageFormat::Zip => {
            archive::extract_zip(input, staging_dir)?;
            let (apps, machos) = discover_or_unpack_nested_pkgs(staging_dir);
            Ok(ExtractedPayload {
                format,
                staging_dir: staging_dir.to_path_buf(),
                discovered_apps: apps,
                discovered_machos: machos,
            })
        }
        PackageFormat::Tar => {
            archive::extract_tar(input, staging_dir)?;
            let (apps, machos) = discover_or_unpack_nested_pkgs(staging_dir);
            Ok(ExtractedPayload {
                format,
                staging_dir: staging_dir.to_path_buf(),
                discovered_apps: apps,
                discovered_machos: machos,
            })
        }
        PackageFormat::Unknown => Err(format!("unsupported macOS package format: {}", input.display())),
    }
}

/// Discover `.app` bundles and Mach-O executables in `staging_dir`. If none are found at the
/// top level (common when a vendor ships a `.pkg` installer inside a `.dmg` or `.zip`), unpack
/// any nested `.pkg` files and re-run discovery.
fn discover_or_unpack_nested_pkgs(staging_dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (apps, machos) = discover_targets(staging_dir);
    if !apps.is_empty() || !machos.is_empty() {
        return (apps, machos);
    }
    let mut nested_pkgs = Vec::new();
    walk_nested_pkgs(staging_dir, &mut nested_pkgs, 0);
    if nested_pkgs.is_empty() {
        return (apps, machos);
    }
    for (idx, pkg_path) in nested_pkgs.iter().enumerate() {
        let out = staging_dir.join(format!(".obuntu_nested_pkg_{idx}"));
        let _ = pkg::extract_pkg(pkg_path, &out);
    }
    discover_targets(staging_dir)
}

fn walk_nested_pkgs(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_nested_pkgs(&p, out, depth + 1);
        } else if p.is_file() && detect_format(&p) == PackageFormat::Pkg {
            out.push(p);
        }
    }
}

fn discover_targets(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut apps = Vec::new();
    let mut machos = Vec::new();
    walk_discover(dir, &mut apps, &mut machos, 0);
    (apps, machos)
}

fn walk_discover(dir: &Path, apps: &mut Vec<PathBuf>, machos: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if p.extension().and_then(|e| e.to_str()) == Some("app")
                && (p.join("Contents/Info.plist").is_file() || p.join("Info.plist").is_file())
            {
                apps.push(p);
            } else {
                walk_discover(&p, apps, machos, depth + 1);
            }
        } else if p.is_file() && detect_format(&p) == PackageFormat::MachO {
            machos.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brew::{parse_cask_json, parse_formula_json, sha256_bytes_hex};
    use crate::compress::{compress_zlib, decompress_zlib};

    #[test]
    fn a_disk_image_that_starts_like_an_archive_is_a_disk_image() {
        let tmp = std::env::temp_dir().join(format!("obuntu-detect-test-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        for magic in [&b"BZh9"[..], &[0x1f, 0x8b, 8, 0], b"PK\x03\x04", &[0xfd, b'7', b'z', b'X', b'Z', 0]] {
            let mut file = magic.to_vec();
            file.resize(2048, 0);
            let path = tmp.join("a");
            fs::write(&path, &file).unwrap();
            assert_ne!(detect_format(&path), PackageFormat::Dmg);
            file[2048 - 512..][..4].copy_from_slice(b"koly");
            fs::write(&path, &file).unwrap();
            assert_eq!(detect_format(&path), PackageFormat::Dmg);
        }
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn nothing_is_written_through_a_link() {
        let tmp = std::env::temp_dir().join(format!("obuntu-link-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let (root, outside) = (tmp.join("root"), tmp.join("outside"));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        safe_write_entry(&root, "out", 0o120777, outside.to_str().unwrap().as_bytes()).unwrap();
        assert!(safe_write_entry(&root, "out/file", 0o100644, b"x").is_err());
        assert!(!outside.join("file").exists());
        let victim = outside.join("victim.txt");
        fs::write(&victim, b"safe").unwrap();
        safe_write_entry(&root, "direct", 0o120777, victim.to_str().unwrap().as_bytes()).unwrap();
        let direct_res = safe_write_entry(&root, "direct", 0o100644, b"overwritten");
        if fs::symlink_metadata(root.join("direct")).is_ok_and(|m| m.is_symlink()) {
            assert!(direct_res.is_err());
        }
        assert_eq!(fs::read(&victim).unwrap(), b"safe");
        safe_write_entry(&root, "in/file", 0o100644, b"x").unwrap();
        assert_eq!(fs::read(root.join("in/file")).unwrap(), b"x");
        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn zlib_compress_roundtrip_and_cpio_extract_work() {
        let orig = b"Obuntu Mac AOT package pipeline zlib test payload";
        let comp = compress_zlib(orig).expect("compress");
        assert_eq!(decompress_zlib(&comp).expect("decompress"), orig);

        // Build a real ODC 070707 CPIO stream with a file + TRAILER!!!
        let mut cpio = Vec::new();
        let name = b"hello.txt\0";
        let body = b"from-pkg";
        let hdr = format!(
            "07070700000100000110064400000000000000000100000000000000000{:06o}{:011o}",
            name.len(),
            body.len()
        );
        cpio.extend_from_slice(hdr.as_bytes());
        cpio.extend_from_slice(name);
        cpio.extend_from_slice(body);
        let trailer = b"TRAILER!!!\0";
        let thdr = format!(
            "07070700000000000000000000000000000000000100000000000000000{:06o}{:011o}",
            trailer.len(),
            0
        );
        cpio.extend_from_slice(thdr.as_bytes());
        cpio.extend_from_slice(trailer);

        let tmp = std::env::temp_dir().join(format!("obuntu-cpio-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let n = pkg::extract_cpio(&cpio, &tmp).expect("extract cpio");
        assert_eq!(n, 1);
        assert_eq!(fs::read_to_string(tmp.join("hello.txt")).unwrap(), "from-pkg");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn homebrew_cask_and_formula_json_parsing_resolves_arch_variations() {
        let cask_json = r#"{
            "token": "raycast",
            "name": ["Raycast"],
            "version": "1.90.0",
            "url": "https://releases.raycast.com/Raycast-x86_64.dmg",
            "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "artifacts": [{"app": ["Raycast.app"]}],
            "variations": {
                "arm64_sequoia": {
                    "url": "https://releases.raycast.com/Raycast-arm64.dmg",
                    "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                }
            }
        }"#;
        let arm_spec = parse_cask_json(cask_json, true).expect("arm64 cask");
        assert_eq!(arm_spec.token, "raycast");
        assert_eq!(arm_spec.download_url, "https://releases.raycast.com/Raycast-arm64.dmg");
        assert_eq!(arm_spec.artifacts, vec!["app:Raycast.app"]);

        let x64_spec = parse_cask_json(cask_json, false).expect("x64 cask");
        assert_eq!(x64_spec.download_url, "https://releases.raycast.com/Raycast-x86_64.dmg");

        let formula_json = r#"{
            "name": "jq",
            "versions": {"stable": "1.7.1"},
            "bottle": {
                "stable": {
                    "files": {
                        "arm64_sequoia": {
                            "url": "https://ghcr.io/v2/homebrew/core/jq/blobs/sha256:1234",
                            "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
                        }
                    }
                }
            }
        }"#;
        let fspec = parse_formula_json(formula_json, true).expect("formula");
        assert_eq!(fspec.token, "jq");
        assert!(fspec.download_url.contains("ghcr.io"));
        assert_eq!(sha256_bytes_hex(b"abc").len(), 64);
    }

    #[test]
    fn nested_pkg_inside_staging_dir_is_unpacked_to_discover_app() {
        // Build a minimal valid ODC 070707 CPIO payload containing Demo.app/Contents/Info.plist
        let mut cpio = Vec::new();
        let member = b"Demo.app/Contents/Info.plist\0";
        let plist = b"<plist><dict><key>CFBundleExecutable</key><string>Demo</string></dict></plist>";
        let hdr = format!(
            "07070700000100000110064400000000000000000100000000000000000{:06o}{:011o}",
            member.len(),
            plist.len()
        );
        cpio.extend_from_slice(hdr.as_bytes());
        cpio.extend_from_slice(member);
        cpio.extend_from_slice(plist);
        let trailer = b"TRAILER!!!\0";
        let thdr = format!(
            "07070700000000000000000000000000000000000100000000000000000{:06o}{:011o}",
            trailer.len(),
            0
        );
        cpio.extend_from_slice(thdr.as_bytes());
        cpio.extend_from_slice(trailer);

        // Wrap the raw CPIO as a zlib-compressed Payload inside a minimal valid `xar!` .pkg
        let payload_comp = compress_zlib(&cpio).expect("compress payload");
        let toc_xml = format!(
            r#"<xar><toc><file id="1"><name>Payload</name><type>file</type><data><offset>0</offset><length>{}</length><encoding style="application/x-zlib"/></data></file></toc></xar>"#,
            payload_comp.len()
        );
        let toc_comp = compress_zlib(toc_xml.as_bytes()).expect("compress toc");
        let mut xar = Vec::new();
        xar.extend_from_slice(b"xar!");
        xar.extend_from_slice(&28u16.to_be_bytes());
        xar.extend_from_slice(&1u16.to_be_bytes());
        xar.extend_from_slice(&(toc_comp.len() as u64).to_be_bytes());
        xar.extend_from_slice(&(toc_xml.len() as u64).to_be_bytes());
        xar.extend_from_slice(&1u32.to_be_bytes());
        xar.extend_from_slice(&toc_comp);
        xar.extend_from_slice(&payload_comp);

        let tmp = std::env::temp_dir().join(format!("obuntu-nested-pkg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let pkg_file = tmp.join("Installer.pkg");
        fs::write(&pkg_file, &xar).unwrap();
        assert_eq!(detect_format(&pkg_file), PackageFormat::Pkg);

        let (apps, _) = discover_or_unpack_nested_pkgs(&tmp);
        assert_eq!(apps.len(), 1);
        assert!(apps[0].ends_with("Demo.app"), "unexpected app path: {:?}", apps[0]);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ios_ipa_archive_is_detected_extracted_and_inspected() {
        // Minimal valid stored-method ZIP containing Payload/DemoIOS.app/Info.plist and Payload/DemoIOS.app/DemoIOS (ARM64 Mach-O header)
        fn push_zip_entry(
            zip: &mut Vec<u8>,
            cd: &mut Vec<u8>,
            name: &[u8],
            body: &[u8],
        ) {
            let lfh_off = zip.len() as u32;
            // Local file header
            zip.extend_from_slice(b"PK\x03\x04");
            zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
            zip.extend_from_slice(&0u16.to_le_bytes()); // flags
            zip.extend_from_slice(&0u16.to_le_bytes()); // method = stored
            zip.extend_from_slice(&0u16.to_le_bytes()); // mod time
            zip.extend_from_slice(&0u16.to_le_bytes()); // mod date
            zip.extend_from_slice(&0u32.to_le_bytes()); // crc32 (stored)
            zip.extend_from_slice(&(body.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(body.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
            zip.extend_from_slice(name);
            zip.extend_from_slice(body);

            // Central directory entry
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&(0o100755u32 << 16).to_le_bytes());
            cd.extend_from_slice(&lfh_off.to_le_bytes());
            cd.extend_from_slice(name);
        }

        let plist = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>uk.osmund.demoios</string>
<key>CFBundleDisplayName</key><string>DemoIOS</string>
<key>CFBundleExecutable</key><string>DemoIOS</string>
<key>MinimumOSVersion</key><string>16.0</string>
</dict></plist>"#;
        // Minimal 32-byte 64-bit ARM64 Mach-O header
        let mut macho = vec![0u8; 32];
        macho[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        macho[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes()); // CPU_TYPE_ARM64
        macho[12..16].copy_from_slice(&2u32.to_le_bytes()); // MH_EXECUTE

        let mut zip = Vec::new();
        let mut cd = Vec::new();
        push_zip_entry(&mut zip, &mut cd, b"Payload/DemoIOS.app/Info.plist", plist);
        push_zip_entry(&mut zip, &mut cd, b"Payload/DemoIOS.app/DemoIOS", &macho);
        let cd_off = zip.len() as u32;
        let cd_len = cd.len() as u32;
        zip.extend_from_slice(&cd);
        // End of central directory
        zip.extend_from_slice(b"PK\x05\x06");
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&2u16.to_le_bytes());
        zip.extend_from_slice(&2u16.to_le_bytes());
        zip.extend_from_slice(&cd_len.to_le_bytes());
        zip.extend_from_slice(&cd_off.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());

        let tmp = std::env::temp_dir().join(format!("osmund-ipa-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let ipa_file = tmp.join("DemoIOS.ipa");
        fs::write(&ipa_file, &zip).unwrap();

        assert_eq!(detect_format(&ipa_file), PackageFormat::Ipa);
        let stage = tmp.join("stage");
        let extracted = extract_package(&ipa_file, &stage).expect("extract .ipa");
        assert_eq!(extracted.format, PackageFormat::Ipa);
        assert_eq!(extracted.discovered_apps.len(), 1);
        assert!(extracted.discovered_apps[0].ends_with("DemoIOS.app"));

        let insp = obuntu_macho::assets::inspect_app_bundle(&extracted.discovered_apps[0])
            .expect("inspect iOS .app inside .ipa");
        assert!(insp.is_ios);
        assert_eq!(insp.bundle_id, "uk.osmund.demoios");
        assert_eq!(insp.min_macos, "16.0");
        assert_eq!(insp.executable_name, "DemoIOS");
        let _ = fs::remove_dir_all(&tmp);
    }
}
