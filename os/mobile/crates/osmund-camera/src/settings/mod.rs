//! Makes the settings files the Pixel 6 Pro's Sony cameras (IMX386 ultrawide, IMX663 front
//! selfie, IMX586 4x telephoto) and DC-PHY receiver need, on the owner's computer, from the
//! owner's own copy of the phone's factory image.
//!
//! The sensor and the camera receiver start only with settings that Google has not published. The
//! phone's stock camera library builds them in small functions. This reads that library out of
//! the factory image and works those functions through step by step (`a64`), noting what they
//! would write. The library itself never runs, and none of it, nor of the results, is in OSmund.

pub mod a64;
pub mod archive;
pub mod dcphy;
pub mod disk;
pub mod imx386;
pub mod library;

use archive::Window;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

const APEX: &str = "apex/com.google.pixel.camera.hal.apex";
const LIBRARY: &str = "lib64/liblyric_hwl.so";

/// Finds the camera library in whatever the owner has: the factory zip, the image zip inside it,
/// vendor.img, the camera's apex, or the library itself. `room` is a file for the unpacked
/// vendor image (650 MB).
pub fn library_from(
    from: &Path,
    room: &Path,
    say: &mut dyn FnMut(&str),
) -> Result<Vec<u8>, String> {
    let file = File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let mut w = Window::whole(file).map_err(|e| format!("{}: {e}", from.display()))?;
    for _ in 0..8 {
        let start = w.read(0, 4)?;
        if start == b"\x7fELF" {
            return w.read(
                0,
                usize::try_from(w.len()).map_err(|_| "too big a library")?,
            );
        }
        if start == b"PK\x03\x04" {
            let entries = archive::entries(&w)?;
            let find = |f: &dyn Fn(&str) -> bool| entries.iter().find(|e| f(&e.name));
            if let Some(e) = find(&|n| n == "vendor.img" || n.ends_with("/vendor.img")) {
                say("Unpacking the vendor image");
                archive::unpack(
                    &w,
                    e,
                    &mut File::create(room).map_err(|e| format!("{}: {e}", room.display()))?,
                )?;
                w = Window::whole(File::open(room).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            } else if let Some(e) = find(&|n| n == "apex_payload.img") {
                w = archive::stored(&w, e)?;
            } else if let Some(e) = find(&|n| {
                n.rsplit('/')
                    .next()
                    .is_some_and(|n| n.starts_with("image-") && n.ends_with(".zip"))
            }) {
                w = archive::stored(&w, e)?;
            } else {
                return Err("this zip isn't a factory image".to_owned());
            }
            continue;
        }
        let disk = disk::Disk::open(w)?;
        say("Reading the camera library");
        if let Some(bytes) = disk.file(LIBRARY)? {
            return Ok(bytes);
        }
        let apex = disk
            .file(APEX)?
            .ok_or("there is no camera software in this image")?;
        w = Window::memory(Arc::new(apex));
    }
    Err("this isn't a factory image".to_owned())
}
