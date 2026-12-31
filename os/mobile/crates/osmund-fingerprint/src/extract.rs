//! Takes Google's fingerprint programs out of the owner's own factory image.
//!
//! OSmund never ships or publishes these. Only what the sensor needs is taken, with every library those
//! programs load, and it stays in a private directory.
use crate::{elf, fail, sha256_file, zip::Zip, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const DEVICE: &str = "raven";
const RUNTIME: &str = "apex/com.android.runtime";
/// Android's C library. It is not in the usual places, and every program needs it.
const C_LIBRARY: [&str; 4] = ["libc.so", "libm.so", "libdl.so", "libdl_android.so"];
const PROGRAMS: [(&str, Side); 7] = [
    ("system/bin/servicemanager", Side::System),
    ("vendor/bin/vndservicemanager", Side::Vendor),
    ("vendor/bin/storageproxyd", Side::Vendor),
    ("vendor/bin/trusty_apploader", Side::Vendor),
    (
        "vendor/bin/hw/android.hardware.security.keymint-service.trusty",
        Side::Vendor,
    ),
    (
        "vendor/bin/hw/android.hardware.gatekeeper-service.trusty",
        Side::Vendor,
    ),
    (
        "vendor/bin/hw/android.hardware.biometrics.fingerprint-service.goodix",
        Side::Vendor,
    ),
];
pub const APP: &str = "vendor/firmware/g6.app";
const LISTS: [&str; 2] = ["vendor/etc/vintf", "system/etc/vintf"];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    System,
    Vendor,
}

impl Side {
    /// Where this side's programs look for libraries, first place first.
    pub fn libraries(self) -> &'static [&'static str] {
        match self {
            Side::System => &["system/lib64", "vendor/lib64"],
            Side::Vendor => &["vendor/lib64", "vendor/lib64/hw", "system/lib64"],
        }
    }
}

/// Reads an ext4 image without mounting it, so without being root.
fn copy_out(image: &Path, request: &str, from: &str, to: &Path) -> Result<()> {
    let to = to.display().to_string();
    if to.contains(|c: char| c.is_whitespace() || c == '"') {
        return fail("the scratch directory's name must not have blanks");
    }
    let done = Command::new("debugfs")
        .arg("-R")
        .arg(format!("{request} {from} {to}"))
        .arg(image)
        .output();
    match done {
        Ok(o) if o.status.success() => Ok(()),
        Ok(_) => fail(format!("{from} could not be read from the image")),
        Err(e) => fail(format!("debugfs (e2fsprogs): {e}")),
    }
}

fn setting<'a>(props: &'a str, name: &str) -> &'a str {
    props
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or("")
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            files_under(&e.path(), out)?;
        } else if e.file_type()?.is_file() {
            out.push(e.path());
        }
    }
    Ok(())
}

/// `factory`: the zip from Google. `images`: instead of it, a directory with vendor.img and system.img.
pub fn extract(
    factory: Option<&Path>,
    images: Option<&Path>,
    out: &Path,
    scratch: &Path,
) -> Result<String> {
    if out.join("root").exists() {
        return fail(format!("{}/root is already there", out.display()));
    }
    let tmp = Scratch::new(scratch)?;
    let all = tmp.0.join("all");
    let images = match (images, factory) {
        (Some(dir), None) => dir.to_path_buf(),
        (None, Some(zip)) => {
            unpack_images(zip, &tmp.0)?;
            tmp.0.clone()
        }
        _ => return fail("give either the factory zip or the images"),
    };
    let (vendor, system) = (images.join("vendor.img"), images.join("system.img"));
    for dir in ["vendor", "system", RUNTIME] {
        fs::create_dir_all(all.join(dir))?;
    }
    for d in ["bin", "lib64", "firmware", "etc"] {
        copy_out(&vendor, "rdump", &format!("/{d}"), &all.join("vendor"))?;
    }
    for d in ["bin", "lib64", "etc"] {
        copy_out(
            &system,
            "rdump",
            &format!("/system/{d}"),
            &all.join("system"),
        )?;
    }
    copy_out(
        &vendor,
        "dump",
        "/build.prop",
        &all.join("vendor/build.prop"),
    )?;
    copy_out(
        &system,
        "dump",
        "/system/build.prop",
        &all.join("system/build.prop"),
    )?;
    let (apex, payload) = (tmp.0.join("runtime.apex"), tmp.0.join("runtime.img"));
    copy_out(
        &system,
        "dump",
        "/system/apex/com.android.runtime.apex",
        &apex,
    )?;
    Zip::open(&apex)?.unpack("apex_payload.img", &payload)?;
    for d in ["bin", "lib64"] {
        copy_out(&payload, "rdump", &format!("/{d}"), &all.join(RUNTIME))?;
    }

    let props = String::from_utf8_lossy(&fs::read(all.join("vendor/build.prop"))?).into_owned();
    let device = setting(&props, "ro.product.vendor.device");
    if device != DEVICE {
        return fail(format!("this image is for {device:?}, not {DEVICE}"));
    }
    let app = fs::read(all.join(APP))?;
    if !app
        .iter()
        .take(64)
        .copied()
        .collect::<Vec<_>>()
        .windows(9)
        .any(|w| w == b"TrustyApp")
    {
        return fail("g6.app is not a Trusty app");
    }
    let take = wanted(&all)?;
    fs::create_dir_all(out)?;
    fs::set_permissions(out, fs::Permissions::from_mode(0o700))?;
    let manifest = put(&all, &take, &out.join("root"))?;
    fs::write(out.join("MANIFEST"), manifest)?;
    let build = setting(&props, "ro.vendor.build.fingerprint");
    fs::write(out.join("SOURCE"), format!("{build}\n"))?;
    Ok(format!("{} files from {build}", take.len()))
}

fn unpack_images(factory: &Path, to: &Path) -> Result<()> {
    let outer = Zip::open(factory)?;
    let inner = outer
        .names()
        .find(|n| n.contains("/image-") && n.ends_with(".zip"))
        .map(String::from);
    let open = || match &inner {
        Some(name) => Zip::open(factory)?.inner(name),
        None => Zip::open(factory),
    };
    // Each with its own open file, as they are read at the same time
    let (vendor, system) = (open()?, open()?);
    std::thread::scope(|s| {
        let v = s.spawn(|| vendor.unpack("vendor.img", &to.join("vendor.img")));
        system.unpack("system.img", &to.join("system.img"))?;
        v.join()
            .unwrap_or_else(|_| fail("vendor.img could not be unpacked"))
    })
}

/// Every file to take, as its path in Android.
fn wanted(all: &Path) -> Result<BTreeSet<String>> {
    let mut take: BTreeSet<String> = PROGRAMS.iter().map(|p| p.0.to_string()).collect();
    take.extend([APP, "vendor/build.prop", "system/build.prop"].map(String::from));
    take.insert(format!("{RUNTIME}/bin/linker64"));
    take.extend(C_LIBRARY.map(|n| format!("{RUNTIME}/lib64/bionic/{n}")));
    for list in LISTS {
        let mut found = Vec::new();
        files_under(&all.join(list), &mut found)?;
        take.extend(
            found
                .iter()
                .filter_map(|f| Some(f.strip_prefix(all).ok()?.display().to_string())),
        );
    }
    let mut todo: Vec<(String, Side)> = PROGRAMS.iter().map(|(p, s)| (p.to_string(), *s)).collect();
    let mut seen = BTreeSet::new();
    while let Some((path, side)) = todo.pop() {
        let needs = elf::needs(&fs::read(all.join(&path)).map_err(|e| format!("{path}: {e}"))?)
            .map_err(|e| format!("{path}: {e}"))?;
        for name in needs.libraries {
            if C_LIBRARY.contains(&name.as_str()) || !seen.insert((name.clone(), side)) {
                continue;
            }
            let place = side
                .libraries()
                .iter()
                .map(|d| format!("{d}/{name}"))
                .find(|p| all.join(p).is_file());
            let Some(place) = place else {
                return fail(format!("{path} needs {name}, which the image doesn't have"));
            };
            take.insert(place.clone());
            todo.push((place, side));
        }
    }
    Ok(take)
}

fn put(all: &Path, take: &BTreeSet<String>, root: &Path) -> Result<String> {
    let mut manifest = String::new();
    let mut dirs = BTreeMap::new();
    let mut parent = |p: &Path| -> Result<()> {
        let d = p.parent().unwrap_or(root).to_path_buf();
        fs::create_dir_all(&d)?;
        dirs.insert(d, ());
        Ok(())
    };
    for path in take {
        let to = root.join(path);
        parent(&to)?;
        fs::copy(all.join(path), &to)?;
        let mode = if path.contains("/bin/") { 0o755 } else { 0o644 };
        fs::set_permissions(&to, fs::Permissions::from_mode(mode))?;
        manifest += &format!("{}  {path}\n", sha256_file(&to)?);
    }
    // The names Android programs know these by
    let mut links: Vec<(String, String)> = C_LIBRARY
        .iter()
        .map(|n| {
            (
                format!("system/lib64/{n}"),
                format!("/{RUNTIME}/lib64/bionic/{n}"),
            )
        })
        .collect();
    for n in ["system/bin/linker64", "system/bin/bootstrap/linker64"] {
        links.push((n.into(), format!("/{RUNTIME}/bin/linker64")));
    }
    for (name, target) in links {
        let to = root.join(name);
        parent(&to)?;
        symlink(target, to)?;
    }
    for (program, _) in PROGRAMS {
        if let Some(start) = elf::needs(&fs::read(root.join(program))?)?.interpreter {
            if root
                .join(start.trim_start_matches('/'))
                .symlink_metadata()
                .is_err()
            {
                return fail(format!("{program} needs {start}, which is not here"));
            }
        }
    }
    Ok(manifest)
}

/// Gone when we are done, also after an error.
struct Scratch(PathBuf);
impl Scratch {
    fn new(within: &Path) -> Result<Scratch> {
        let dir = within.join(format!("osmund-fingerprint-{}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        Ok(Scratch(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
