//! Native Windows Package & Installer Pipeline:
//! - `.msi` (pure-Rust OLE2 CFB + MSI tables + embedded/external `.cab` MSZIP/LZX)
//! - `.msix` / `.appx` (`AppxManifest.xml` + ZIP Store/Deflate)
//! - `.cab` (`MSCF` MSZIP/LZX)
//! - `.zip` portable archives
//! - Self-extracting `.exe` installers (PE overlay scanner: CAB, ZIP, NSIS, Inno, 7z, WiX Burn)
//! - PE `RT_GROUP_ICON` -> PNG extraction & XDG `.desktop` launcher registration.

pub mod cab;
pub mod cfb;
pub mod deflate;
pub mod zip_msix;

use cab::CabArchive;
use cfb::MsiPackage;
use obuntu_win_pe::PeFile;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageKind {
    Msi,
    Msix,
    Cab,
    Zip,
    PeExecutable { sfx_overlay: Option<&'static str> },
    Unknown,
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub app_id: String,
    pub app_name: String,
    pub kind: PackageKind,
    pub prefix_dir: PathBuf,
    pub install_dir: PathBuf,
    pub extracted_files: Vec<PathBuf>,
    pub main_executable: Option<PathBuf>,
    pub icon_png: Option<PathBuf>,
    pub desktop_entry: Option<PathBuf>,
}

/// Detects the Windows package/installer type by magic bytes & PE overlay inspection.
pub fn detect_package_kind(bytes: &[u8]) -> PackageKind {
    if bytes.len() >= 8 && bytes[0..8] == cfb::CFB_MAGIC {
        return PackageKind::Msi;
    }
    if bytes.len() >= 4 && &bytes[0..4] == cab::CAB_MAGIC {
        return PackageKind::Cab;
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04" {
        if let Ok(entries) = zip_msix::extract_zip_bytes(bytes) {
            if entries.iter().any(|e| {
                e.name.eq_ignore_ascii_case("AppxManifest.xml")
                    || e.name.eq_ignore_ascii_case("AppxMetadata/AppxBundleManifest.xml")
            }) {
                return PackageKind::Msix;
            }
        }
        return PackageKind::Zip;
    }
    if let Ok(pe) = PeFile::parse(bytes) {
        let ov = pe.overlay();
        let sfx = if ov.windows(4).any(|w| w == b"MSCF") {
            Some("CAB-overlay")
        } else if ov.windows(4).any(|w| w == b"PK\x03\x04") {
            Some("ZIP-overlay")
        } else if ov.windows(12).any(|w| w == b"NullsoftInst") {
            Some("NSIS")
        } else if ov.windows(10).any(|w| w == b"Inno Setup") {
            Some("InnoSetup")
        } else if ov.windows(6).any(|w| w == b"7z\xBC\xAF\x27\x1C") {
            Some("7z-SFX")
        } else if ov.windows(4).any(|w| w == b".wix") {
            Some("WiX-Burn")
        } else {
            None
        };
        return PackageKind::PeExecutable { sfx_overlay: sfx };
    }
    PackageKind::Unknown
}

/// Unpacks any supported Windows package (`.msi`, `.msix`/`.appx`, `.cab`, `.zip`, or `.exe`)
/// cleanly into an isolated prefix without ever running `msiexec`, extracts any PE icon to PNG,
/// and optionally creates a native XDG `.desktop` launcher entry.
pub fn install_package(
    pkg_path: &Path,
    prefix_override: Option<&Path>,
    write_desktop: bool,
    cli_binary_path: &str,
) -> Result<InstallReport, String> {
    let bytes = std::fs::read(pkg_path).map_err(|e| format!("read {}: {e}", pkg_path.display()))?;
    let kind = detect_package_kind(&bytes);
    let stem = pkg_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("winapp");
    let mut app_name = stem.to_string();
    let mut preferred_exe_name: Option<String> = None;

    let mut pending_files: Vec<(String, Vec<u8>)> = Vec::new();
    match kind {
        PackageKind::Msi => {
            let msi = MsiPackage::parse(&bytes)?;
            if let Some(p) = msi.properties.get("ProductName") {
                if !p.is_empty() { app_name = p.clone(); }
            }
            // Build file-key -> clean filename map from MSI `File` table
            let mut key_to_name = std::collections::HashMap::new();
            for (k, n) in &msi.file_entries {
                key_to_name.insert(k.to_ascii_lowercase(), n.clone());
            }
            for (_, cab_bytes) in &msi.embedded_cabs {
                let cab = CabArchive::parse(cab_bytes)?;
                for (name, data) in cab.extract_all(cab_bytes)? {
                    let mapped = key_to_name
                        .get(&name.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or(name);
                    pending_files.push((mapped, data));
                }
            }
        }
        PackageKind::Cab => {
            let cab = CabArchive::parse(&bytes)?;
            pending_files.extend(cab.extract_all(&bytes)?);
        }
        PackageKind::Msix | PackageKind::Zip => {
            let mut entries = zip_msix::extract_zip_bytes(&bytes)?;
            // If this is a Microsoft `.msixbundle`, automatically select & unwrap the x64 `.msix` payload!
            if let Some(x64_msix) = entries.iter().find(|e| {
                let l = e.name.to_ascii_lowercase();
                (l.ends_with(".msix") || l.ends_with(".appx")) && (l.contains("_x64") || l.contains("x86_64"))
            }) {
                if let Ok(inner) = zip_msix::extract_zip_bytes(&x64_msix.data) {
                    entries = inner;
                }
            }
            for e in entries {
                if e.name.eq_ignore_ascii_case("AppxManifest.xml") {
                    if let Ok(xml) = std::str::from_utf8(&e.data) {
                        let m = zip_msix::parse_appx_manifest(xml);
                        if let Some(dn) = m.display_name {
                            if !dn.starts_with("ms-resource:") && !dn.is_empty() {
                                app_name = dn;
                            } else if let Some(id) = m.identity_name {
                                app_name = id;
                            }
                        } else if let Some(id) = m.identity_name {
                            app_name = id;
                        }
                        preferred_exe_name = m.executable;
                    }
                }
                pending_files.push((e.name, e.data));
            }
        }
        PackageKind::PeExecutable { sfx_overlay } => {
            if let Ok(pe) = PeFile::parse(&bytes) {
                let ov = pe.overlay();
                if sfx_overlay == Some("CAB-overlay") {
                    if let Some(pos) = ov.windows(4).position(|w| w == b"MSCF") {
                        if let Ok(cab) = CabArchive::parse(&ov[pos..]) {
                            if let Ok(files) = cab.extract_all(&ov[pos..]) {
                                pending_files.extend(files);
                            }
                        }
                    }
                } else if sfx_overlay == Some("ZIP-overlay") {
                    if let Some(pos) = ov.windows(4).position(|w| w == b"PK\x03\x04") {
                        if let Ok(entries) = zip_msix::extract_zip_bytes(&ov[pos..]) {
                            for e in entries {
                                pending_files.push((e.name, e.data));
                            }
                        }
                    }
                } else if matches!(sfx_overlay, Some("NSIS" | "7z-SFX")) {
                    // Self-hosted native Windows 7z.exe extraction (zero Wine, zero external host tools)
                    if let Some(extracted) = extract_sfx_with_native_7z(cli_binary_path, pkg_path) {
                        pending_files.extend(extracted);
                    }
                }
            }
            if pending_files.is_empty() {
                let fname = pkg_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("app.exe")
                    .to_string();
                pending_files.push((fname, bytes));
            }
        }
        PackageKind::Unknown => {
            return Err(format!("unrecognized Windows package format: {}", pkg_path.display()));
        }
    }

    let app_id = sanitize_id(&app_name);
    let prefix_dir = match prefix_override {
        Some(p) => p.to_path_buf(),
        None => {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            PathBuf::from(home).join(".local/share/obuntu-win-aot/prefixes").join(&app_id)
        }
    };
    let install_dir = prefix_dir.join("drive_c/Program Files").join(&app_id);
    std::fs::create_dir_all(&install_dir).map_err(|e| format!("create install dir: {e}"))?;

    let mut extracted_files = Vec::new();
    let mut main_executable: Option<PathBuf> = None;
    let mut icon_png: Option<PathBuf> = None;

    for (rel, data) in pending_files {
        let safe_rel = sanitize_rel_path(&rel);
        let dst = install_dir.join(&safe_rel);
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&dst, &data).map_err(|e| format!("write {}: {e}", dst.display()))?;
        let lower = safe_rel.to_ascii_lowercase();
        if lower.ends_with(".exe") {
            let fname_lower = dst
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_uninstaller = fname_lower.contains("uninst") || fname_lower.contains("updater");
            let cur_is_uninstaller = main_executable
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .map(|s| {
                    let l = s.to_ascii_lowercase();
                    l.contains("uninst") || l.contains("updater")
                })
                .unwrap_or(false);
            let is_preferred = preferred_exe_name
                .as_ref()
                .map(|p| lower.ends_with(&p.to_ascii_lowercase()))
                .unwrap_or(false);
            if main_executable.is_none() || is_preferred || (cur_is_uninstaller && !is_uninstaller) {
                main_executable = Some(dst.clone());
            }
            if (icon_png.is_none() || !is_uninstaller) && icon_png.is_none() {
                if let Ok(pe) = PeFile::parse(&data) {
                    if let Some(ico) = pe.extract_best_icon_png() {
                        let ipath = prefix_dir.join(format!("{app_id}.png"));
                        if std::fs::write(&ipath, &ico.png_bytes).is_ok() {
                            icon_png = Some(ipath);
                        }
                    }
                }
            }
        }
        extracted_files.push(dst);
    }

    let mut desktop_entry = None;
    // Persist installed app metadata into prefix/registry.tsv (HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\<app_id>)
    let reg_path = prefix_dir.join("registry.tsv");
    let reg_key = format!("HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL\\{}", app_id.to_ascii_uppercase());
    let mut reg_lines = std::fs::read_to_string(&reg_path).unwrap_or_default();
    reg_lines.push_str(&format!("{reg_key}\tDisplayName\tSZ\t{app_name}\n"));
    reg_lines.push_str(&format!("{reg_key}\tInstallLocation\tSZ\tC:\\Program Files\\{app_id}\n"));
    let _ = std::fs::write(&reg_path, reg_lines);

    if write_desktop {
        if let Some(ref exe) = main_executable {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            let apps_dir = PathBuf::from(home).join(".local/share/applications");
            let _ = std::fs::create_dir_all(&apps_dir);
            let dpath = apps_dir.join(format!("obuntu-win-{app_id}.desktop"));
            let icon_line = icon_png
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "application-x-ms-dos-executable".to_string());
            let content = format!(
                "[Desktop Entry]\nType=Application\nName={app_name}\nExec={cli_binary_path} exec --prefix \"{}\" \"{}\"\nIcon={icon_line}\nCategories=Utility;\nStartupWMClass=obuntu-win-{app_id}\n",
                prefix_dir.display(),
                exe.display()
            );
            if std::fs::write(&dpath, content).is_ok() {
                desktop_entry = Some(dpath);
            }
        }
    }

    Ok(InstallReport {
        app_id,
        app_name,
        kind,
        prefix_dir,
        install_dir,
        extracted_files,
        main_executable,
        icon_png,
        desktop_entry,
    })
}

fn sanitize_id(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let trimmed = s.trim_matches('-');
    if trimmed.is_empty() { "winapp".into() } else { trimmed.to_string() }
}

fn sanitize_rel_path(rel: &str) -> String {
    rel.replace('\\', "/")
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect::<Vec<_>>()
        .join("/")
}

fn find_installed_7z_exe() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OBUNTU_WIN_7Z_EXE") {
        let pb = PathBuf::from(p);
        if pb.is_file() { return Some(pb); }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates = [
        PathBuf::from(&home).join(".local/share/obuntu-win-aot/prefixes"),
        PathBuf::from(&home).join("obuntu-win-work/installed"),
    ];
    for root in candidates {
        if let Some(found) = walk_find_file(&root, "7z.exe", 6) {
            return Some(found);
        }
    }
    None
}

fn walk_find_file(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 { return None; }
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() && p.file_name().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case(target)).unwrap_or(false) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(f) = walk_find_file(&p, target, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

fn extract_sfx_with_native_7z(cli_binary_path: &str, pkg_path: &Path) -> Option<Vec<(String, Vec<u8>)>> {
    let seven_z = find_installed_7z_exe()?;
    let tmp = std::env::temp_dir().join(format!("obuntu-win-sfx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).ok()?;
    let abs_pkg = std::fs::canonicalize(pkg_path).ok()?;
    let win_pkg = format!("Z:{}", abs_pkg.to_string_lossy().replace('/', "\\"));
    let win_out = format!("-oZ:{}", tmp.to_string_lossy().replace('/', "\\"));
    let status = std::process::Command::new(cli_binary_path)
        .arg("exec")
        .arg(&seven_z)
        .arg("--")
        .arg("x")
        .arg("-y")
        .arg(&win_out)
        .arg(&win_pkg)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    let mut out = Vec::new();
    if status.success() {
        collect_dir_files(&tmp, &tmp, &mut out);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if out.is_empty() { None } else { Some(out) }
}

fn collect_dir_files(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_dir_files(root, &p, out);
        } else if p.is_file() {
            if let (Ok(rel), Ok(data)) = (p.strip_prefix(root), std::fs::read(&p)) {
                let rel_s = rel.to_string_lossy().replace('\\', "/");
                // Skip NSIS internal metadata folders like $PLUGINSDIR
                if !rel_s.starts_with("$PLUGINSDIR/") {
                    out.push((rel_s, data));
                }
            }
        }
    }
}
