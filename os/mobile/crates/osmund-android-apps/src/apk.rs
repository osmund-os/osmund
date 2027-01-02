//! What an app says about itself, before anything is installed. Nothing in it is run.

use crate::res::{xml, Element, Table, Value};
use crate::sign::{self, Signer};
use crate::zip::Zip;
use crate::{bad, problem, Result};
use osmund_android_bridge::link::good_package;
use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};

/// What our Android is.
pub const ANDROID: u32 = 36;
#[cfg(target_arch = "x86_64")]
pub const CODE: &str = "x86_64";
#[cfg(not(target_arch = "x86_64"))]
pub const CODE: &str = "arm64-v8a";

const LARGEST_APP: u64 = 4 << 30;
const LARGEST_MANIFEST: u64 = 8 << 20;
const LARGEST_TABLE: u64 = 128 << 20;
const LARGEST_ICON: u64 = 8 << 20;

#[derive(Debug, Clone, Default)]
pub struct App {
    pub package: String,
    pub name: String,
    pub version: String,
    pub version_code: u64,
    pub size: u64,
    pub signer: Signer,
    pub min_android: u32,
    pub target_android: u32,
    pub native: BTreeSet<String>,
    pub needs_google: &'static str,
    pub permissions: BTreeSet<String>,
    /// A PNG.
    pub icon: Option<Vec<u8>>,
    pub warnings: Vec<String>,
    /// Empty if it fits this phone.
    pub why_not: String,
    /// The packages to install, in order: the app, then the parts for this phone.
    pub files: Vec<PathBuf>,
}

/// Android's own numbers for attributes.
mod id {
    pub const LABEL: u32 = 0x0101_0001;
    pub const ICON: u32 = 0x0101_0002;
    pub const NAME: u32 = 0x0101_0003;
    pub const VERSION_CODE: u32 = 0x0101_021b;
    pub const VERSION_NAME: u32 = 0x0101_021c;
    pub const MIN: u32 = 0x0101_020c;
    pub const TARGET: u32 = 0x0101_0270;
    pub const MAX: u32 = 0x0101_0271;
    pub const VERSION_MAJOR: u32 = 0x0101_0576;
    pub const ROUND_ICON: u32 = 0x0101_052c;
    pub const REQUIRED: u32 = 0x0101_028e;
    pub const DRAWABLE: u32 = 0x0101_0199;
}

fn number(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Number(n) => Some(*n),
        Value::Text(t) => t.parse().ok(),
        Value::Resource(_) => None,
    }
}

fn plain(s: &str, most: usize) -> String {
    let hides = |c: char| {
        c.is_control()
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}')
    };
    s.chars()
        .filter(|c| !hides(*c))
        .take(most)
        .collect::<String>()
        .trim()
        .into()
}

struct Opened {
    zip: Zip,
    manifest: Vec<Element>,
}

fn open(path: &Path) -> Result<Opened> {
    let f = File::open(path).map_err(|_| crate::Problem {
        error: "not-found",
        message: "That file is not there any more.".into(),
    })?;
    let m = f.metadata().map_err(|e| bad(&e.to_string()))?;
    if !m.is_file() || m.len() > LARGEST_APP {
        return Err(bad("This is not an Android app."));
    }
    let zip = Zip::open(f)?;
    if !zip.has("AndroidManifest.xml") {
        return Err(bad("This is not an Android app."));
    }
    let manifest = xml(&zip.get("AndroidManifest.xml", LARGEST_MANIFEST)?)?;
    if manifest.first().is_none_or(|e| e.name != "manifest") {
        return Err(bad("This is not an Android app."));
    }
    Ok(Opened { zip, manifest })
}

impl Opened {
    fn root(&self, id: u32, name: &str) -> Option<&Value> {
        self.manifest[0].get(id, name)
    }
    fn text(&self, v: Option<&Value>, table: Option<&Table>) -> Option<String> {
        match v? {
            Value::Text(t) => Some(t.clone()),
            Value::Resource(id) => table?.text(*id),
            Value::Number(n) => Some(n.to_string()),
        }
    }
    fn package(&self) -> Result<String> {
        match self.root(0, "package") {
            Some(Value::Text(p)) if good_package(p) || p == "android" => Ok(p.clone()),
            _ => Err(bad("This app has no proper name.")),
        }
    }
    fn version_code(&self) -> u64 {
        let n = |id, name| number(self.root(id, name)).unwrap_or(0) as u64;
        n(id::VERSION_MAJOR, "versionCodeMajor") << 32 | n(id::VERSION_CODE, "versionCode")
    }
    fn native(&self) -> BTreeSet<String> {
        let libs = self.zip.entries.keys().filter_map(|n| {
            n.strip_prefix("lib/")?
                .split_once('/')
                .filter(|(_, f)| f.ends_with(".so"))
        });
        libs.map(|(a, _)| a.to_string()).collect()
    }
    /// What kind of part this is, such as `config.xxhdpi`, or "" for the app itself.
    fn part(&self) -> String {
        self.text(self.root(0, "split"), None).unwrap_or_default()
    }
}

/// Reads one package, or a bundle of them (.apks, .xapk, .apkm), which is unpacked into `work`.
pub fn inspect(path: &Path, work: &Path) -> Result<App> {
    let f = File::open(path).map_err(|_| crate::Problem {
        error: "not-found",
        message: "That file is not there any more.".into(),
    })?;
    let size = f.metadata().map_err(|e| bad(&e.to_string()))?.len();
    if size > LARGEST_APP {
        return Err(bad("This file is too large to be an app."));
    }
    let outer = Zip::open(f)?;
    let files = if outer.has("AndroidManifest.xml") {
        vec![path.to_path_buf()]
    } else {
        unpack(&outer, work)?
    };
    let mut app = of(files)?;
    app.size = size;
    Ok(app)
}

fn unpack(outer: &Zip, work: &Path) -> Result<Vec<PathBuf>> {
    let mut names: Vec<&String> = outer
        .entries
        .keys()
        .filter(|n| n.to_ascii_lowercase().ends_with(".apk"))
        .collect();
    names.sort();
    // Bundles made by Google's tool also hold whole apps for very old phones
    names.retain(|n| !n.starts_with("standalones/"));
    if names.is_empty() || names.len() > 200 {
        return Err(bad("This is not an Android app."));
    }
    if outer.entries.keys().any(|n| n.ends_with(".obb")) {
        return problem(
            "not-yet",
            "This app brings large extra files (OBB). That is not supported yet.",
        );
    }
    std::fs::create_dir_all(work).map_err(|e| bad(&e.to_string()))?;
    let (mut out, mut total) = (vec![], 0u64);
    for (i, n) in names.into_iter().enumerate() {
        total += outer.entries[n].size;
        if total > LARGEST_APP {
            return Err(bad("This file is too large to be an app."));
        }
        // Names inside the bundle are never used as names on disk
        let to = work.join(format!("{i}.apk"));
        let mut f = File::create(&to).map_err(|e| bad(&e.to_string()))?;
        outer.copy(n, LARGEST_APP, &mut f)?;
        out.push(to);
    }
    Ok(out)
}

/// Whether a part is for this phone: its processor, its sharpness, or a language the phone uses.
fn wanted(part: &str) -> bool {
    let Some((_, what)) = part
        .rsplit_once("config.")
        .or(part.strip_prefix("config.").map(|w| ("", w)))
    else {
        return true;
    };
    const CODES: [&str; 7] = [
        "armeabi",
        "armeabi_v7a",
        "arm64_v8a",
        "x86",
        "x86_64",
        "mips",
        "mips64",
    ];
    const SHARP: [&str; 7] = [
        "ldpi", "mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi", "tvdpi",
    ];
    if CODES.contains(&what) {
        return what == CODE.replace('-', "_");
    }
    if SHARP.contains(&what) {
        return what == "xxhdpi" || what == "xxxhdpi";
    }
    true // languages are small
}

fn of(files: Vec<PathBuf>) -> Result<App> {
    let mut opened = files
        .into_iter()
        .map(|p| open(&p).map(|o| (p, o)))
        .collect::<Result<Vec<_>>>()?;
    let base = opened
        .iter()
        .position(|(_, o)| o.part().is_empty())
        .ok_or_else(|| bad("The app itself is missing from this file."))?;
    let base = opened.swap_remove(base);
    let (path, o) = (&base.0, &base.1);
    let table = if o.zip.has("resources.arsc") {
        o.zip.get("resources.arsc", LARGEST_TABLE)?
    } else {
        vec![]
    };
    let table = if table.is_empty() {
        None
    } else {
        Some(Table::read(&table)?)
    };
    let table = table.as_ref();

    let mut app = App {
        package: o.package()?,
        version_code: o.version_code(),
        native: o.native(),
        ..Default::default()
    };
    if app.package == "android" {
        return problem("refused", "This file would replace Android itself.");
    }
    app.version = plain(
        &o.text(o.root(id::VERSION_NAME, "versionName"), table)
            .unwrap_or_default(),
        60,
    );
    app.signer = match sign::of(&o.zip)? {
        Some(s) => s,
        None if sign::old_kind(&o.zip) => {
            return problem(
                "not-for-this-phone",
                "This app is signed in an old way that Android no longer trusts.",
            )
        }
        None => {
            return Err(bad(
                "This app is not signed, so nobody can tell who made it.",
            ))
        }
    };
    app.files = vec![path.clone()];
    for (path, part) in &opened {
        if part.package()? != app.package
            || part.version_code() != app.version_code
            || part.part().is_empty()
        {
            return Err(bad("The parts of this app do not belong together."));
        }
        if sign::of(&part.zip)?.as_ref() != Some(&app.signer) {
            return Err(bad(
                "The parts of this app are not all from the same maker.",
            ));
        }
        app.native.extend(part.native());
        if wanted(&part.part()) {
            app.files.push(path.clone());
        }
    }

    let mut google = (false, false);
    let mut application = None;
    let mut required_library = false;
    for e in &o.manifest {
        let text = |id, name| o.text(e.get(id, name), table).unwrap_or_default();
        match e.name.as_str() {
            "uses-sdk" => {
                app.min_android = number(e.get(id::MIN, "minSdkVersion")).unwrap_or(1);
                app.target_android =
                    number(e.get(id::TARGET, "targetSdkVersion")).unwrap_or(app.min_android);
            }
            "uses-permission" | "uses-permission-sdk-23" => {
                let p = plain(&text(id::NAME, "name"), 200);
                let until = number(e.get(id::MAX, "maxSdkVersion")).unwrap_or(u32::MAX);
                if until >= ANDROID && !p.is_empty() && app.permissions.len() < 1000 {
                    google.0 |= p.starts_with("com.google.android.");
                    app.permissions.insert(p);
                }
            }
            "application" if application.is_none() => application = Some(e),
            "uses-library" => {
                let must = number(e.get(id::REQUIRED, "required")).is_none_or(|n| n != 0);
                required_library |=
                    must && text(id::NAME, "name").starts_with("com.google.android.");
            }
            "meta-data" if text(id::NAME, "name") == "com.google.android.gms.version" => {
                google.0 = true
            }
            "service" | "receiver" | "provider" | "activity" => {
                let n = text(id::NAME, "name");
                google.0 |= n.starts_with("com.google.android.gms.")
                    || n.starts_with("com.google.firebase.");
                // Only apps that check with Google's licence service, or are kept in Play's own wrapper
                google.1 |= n.starts_with("com.pairip.licensecheck")
                    || n.starts_with("com.android.vending.");
            }
            _ => {}
        }
    }
    google.1 |= required_library
        || app
            .permissions
            .contains("com.android.vending.CHECK_LICENSE");
    app.needs_google = if google.1 {
        "probably"
    } else if google.0 {
        "some"
    } else {
        "no"
    };

    let application = application.ok_or_else(|| bad("This file has no app in it."))?;
    let name = o
        .text(application.get(id::LABEL, "label"), table)
        .unwrap_or_default();
    app.name = Some(plain(&name, 60))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| app.package.clone());
    let icon = application
        .get(id::ICON, "icon")
        .or(application.get(id::ROUND_ICON, "roundIcon"));
    let sharper: Vec<&Opened> = std::iter::once(o)
        .chain(opened.iter().map(|(_, o)| o))
        .collect();
    app.icon = icon.and_then(|i| icon_of(&sharper, table?, i, 0));

    if app.min_android > ANDROID {
        app.why_not = "It needs a newer Android than this phone has.".into();
    } else if !app.native.is_empty() && !app.native.contains(CODE) {
        let old = app.native.iter().all(|n| n.starts_with("arm"));
        app.why_not = if old {
            "It is for older, 32-bit phones."
        } else {
            "It is for another kind of processor."
        }
        .into();
    } else if app.target_android < 24 {
        // Android 16 refuses these itself
        app.why_not = "It was made for an Android so old that it is no longer safe to run.".into();
    } else if app.target_android < 30 {
        app.warnings
            .push("This app was made for a much older Android. Some of it may not work.".into());
    }
    Ok(app)
}

/// The sharpest picture we can show. Icons that are only drawn by Android (vector) are left for after
/// installing, when Android draws them for us.
fn icon_of(files: &[&Opened], table: &Table, icon: &Value, depth: u32) -> Option<Vec<u8>> {
    let Value::Resource(number) = icon else {
        return None;
    };
    let mut all = table.choices(*number);
    all.retain(|c| c.version <= ANDROID as u16);
    // 0xfffe is "any sharpness", used for drawn icons: last
    all.sort_by_key(|c| {
        std::cmp::Reverse(if c.sharpness >= 0xfffe {
            0
        } else {
            c.sharpness
        })
    });
    for c in &all {
        match &c.value {
            Value::Text(path) => {
                let Some(b) = files
                    .iter()
                    .find_map(|f| f.zip.get(path, LARGEST_ICON).ok())
                else {
                    continue;
                };
                if let Some(png) = picture(&b) {
                    return Some(png);
                }
                // An icon in layers: the front one will do
                let front = xml(&b).ok().and_then(|e| {
                    let front = e.iter().find(|e| e.name == "foreground")?;
                    front.get(id::DRAWABLE, "drawable").cloned()
                });
                if let Some(png) = front
                    .filter(|_| depth < 3)
                    .and_then(|f| icon_of(files, table, &f, depth + 1))
                {
                    return Some(png);
                }
            }
            r @ Value::Resource(_) if depth < 5 => {
                if let Some(png) = icon_of(files, table, r, depth + 1) {
                    return Some(png);
                }
            }
            _ => {}
        }
    }
    None
}

/// Decoded and written anew, so that the shell never reads what the app's maker wrote.
fn picture(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(b))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    (
        limits.max_image_width,
        limits.max_image_height,
        limits.max_alloc,
    ) = (Some(8192), Some(8192), Some(300 << 20));
    r.limits(limits);
    let i = r.decode().ok()?;
    let i = if i.width() > 192 || i.height() > 192 {
        i.thumbnail(192, 192)
    } else {
        i
    };
    let mut out = std::io::Cursor::new(vec![]);
    i.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}
