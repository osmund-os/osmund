//! Makes the camera's settings files from the owner's own factory image. Run it on a computer.
#![forbid(unsafe_code)]

use osmund_camera::settings::{self, dcphy, imx386, library::Library};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str =
    "osmund-camera-settings: the settings the Pixel 6 Pro's cameras need, from its factory image

  osmund-camera-settings --from raven-...-factory-....zip --out FOLDER [--room FILE]

--from also takes the image zip inside it, vendor.img, the camera's .apex or liblyric_hwl.so.
--room is where the vendor image is unpacked for a moment (650 MB); usually beside FOLDER.

Writes imx386-uw.bin, imx663-front.bin, imx586-tele.bin and gs101-dcphy.bin for the phone
whose software they came from. Copy them to /usr/lib/firmware/osmund/camera on that phone.
Don't publish them: they are Google's.
";

/// Removes the unpacked image however this ends.
struct Room(PathBuf);

impl Drop for Room {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
    };
    let (Some(from), Some(out)) = (value("--from"), value("--out")) else {
        return Err(HELP.to_owned());
    };
    let out = Path::new(out);
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let room = value("--room").map_or_else(|| out.join(".vendor.img.part"), PathBuf::from);
    if room.exists() {
        return Err(format!("{} is in the way: move it first", room.display()));
    }
    let room = Room(room);

    let bytes = settings::library_from(Path::new(from), &room.0, &mut |s| eprintln!("{s}"))?;
    drop(room);
    eprintln!("Working out the settings");
    let library = Library::read(&bytes)?;
    // All or nothing
    let files = [
        ("imx386-uw.bin", imx386::make(&library)?),
        ("imx663-front.bin", imx386::make_imx663(&library)?),
        ("imx586-tele.bin", imx386::make_imx586(&library)?),
        ("gs101-dcphy.bin", dcphy::make(&library)?),
    ];
    for (name, bytes) in files {
        let path = out.join(name);
        let part = out.join(format!(".{name}.part"));
        let write = || {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&part)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            std::fs::rename(&part, &path)
        };
        write().map_err(|e| format!("{}: {e}", path.display()))?;
        println!("{} ({} bytes)", path.display(), bytes.len());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e.trim_end());
            ExitCode::FAILURE
        }
    }
}
