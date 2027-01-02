//! The list of Android's modules, which its package manager will not start without. On a phone `apexd`
//! keeps it, and can also update modules. Ours are part of the image and never change by themselves.

use osmund_driver_host::binder::{Binder, WHAT};
use osmund_driver_host::parcel::{Parcel, Reader};
use osmund_driver_host::{manager, Result};

const INTERFACE: &str = "android.apex.IApexService";

/// Android 16's numbers for these calls.
mod calls {
    pub const SESSIONS: u32 = 4;
    pub const STAGED: u32 = 6;
    pub const ACTIVE: u32 = 7;
    pub const ALL: u32 = 8;
    pub const SNAPSHOT: u32 = 11;
    pub const BOOT_COMPLETED: u32 = 20;
    pub const SIZE_COMPRESSED: u32 = 21;
    pub const RESERVE: u32 = 22;
}

fn vendor(name: &str) -> bool {
    name.contains(".hardware.")
}

/// Where the packed module is. It is still read for its description.
pub fn file(name: &str) -> String {
    let part = if vendor(name) { "vendor" } else { "system" };
    format!("/{part}/apex/{name}.apex")
}

fn list() -> Parcel {
    let names: Vec<String> = std::fs::read_dir("/flat")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let p = Parcel::fine().i32(names.len() as i32);
    names.iter().fold(p, |p, name| {
        let file = file(name);
        p.group(|p| {
            p.text(name)
                .text(&file)
                .text(&file)
                .i64(360_000_000)
                .text("")
                .flag(true) // as made
                .flag(true) // in use
                .flag(false)
                .flag(false)
                .i32(if vendor(name) { 3 } else { 0 })
        })
    })
}

pub fn serve() -> Result<()> {
    let b = Binder::open()?;
    while manager::add_local(&b, "apexservice", 1).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    b.serve(|l| {
        if l.code == WHAT {
            return Some(Parcel::default().text(INTERFACE));
        }
        if Reader::new(&l.data).interface()? != INTERFACE {
            return None;
        }
        match l.code {
            calls::ACTIVE | calls::ALL => Some(list()),
            calls::SESSIONS | calls::STAGED => Some(Parcel::fine().i32(0)),
            calls::SNAPSHOT..=calls::BOOT_COMPLETED | calls::RESERVE => Some(Parcel::fine()),
            calls::SIZE_COMPRESSED => Some(Parcel::fine().i64(0)),
            // Nothing here can install or change a module
            _ => Some(Parcel::default().i32(-7).text("modules are part of the system here").i32(0)),
        }
    })
}
