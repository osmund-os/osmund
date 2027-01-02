//! Android's network keeps tables in the kernel (BPF), which the sandbox refuses. The shim in every
//! program answers for them, and needs to know how big each table's keys and values are. Android's own
//! programs for the kernel say so.

use std::fs;
use std::io::Result;
use std::path::Path;

const FROM: &str = "/flat/com.android.tethering/etc/bpf";
const TO: &str = "/dev/osmund-tables";

fn number(b: &[u8], at: usize, n: usize) -> Option<usize> {
    let mut all = [0; 8];
    all[..n].copy_from_slice(b.get(at..at.checked_add(n)?)?);
    Some(u64::from_le_bytes(all) as usize)
}

fn text(b: &[u8], at: usize) -> Option<&str> {
    std::str::from_utf8(b.get(at..)?.split(|c| *c == 0).next()?).ok()
}

/// The tables in one of those programs, which are ordinary ELF files: name, kind, key size, value size.
fn tables(b: &[u8]) -> Option<Vec<(String, [u32; 3])>> {
    let (sections, each, count, names) = (number(b, 40, 8)?, number(b, 58, 2)?, number(b, 60, 2)?, number(b, 62, 2)?);
    let section = |i: usize| -> Option<(usize, usize, usize, usize, usize)> {
        let s = sections + i * each;
        Some((number(b, s, 4)?, number(b, s + 4, 4)?, number(b, s + 24, 8)?, number(b, s + 32, 8)?, number(b, s + 40, 4)?))
    };
    let names = section(names)?.2;
    let here = (0..count).find(|i| section(*i).and_then(|s| text(b, names + s.0)) == Some("maps"))?;
    let (_, _, from, size, _) = section(here)?;
    let (_, _, symbols, symbols_size, link) = (0..count).filter_map(section).find(|s| s.1 == 2)?;
    let symbol_names = section(link)?.2;
    let mut out = vec![];
    for s in (symbols..symbols + symbols_size).step_by(24) {
        let (name, at) = (number(b, s, 4)?, number(b, s + 8, 8)?);
        if number(b, s + 6, 2)? == here && at + 12 <= size {
            let d = from + at;
            let n = |i: usize| number(b, d + 4 * i, 4).map(|n| n as u32);
            out.push((text(b, symbol_names + name)?.to_string(), [n(0)?, n(1)?, n(2)?]));
        }
    }
    Some(out)
}

fn folder(from: &Path) -> Result<()> {
    for e in fs::read_dir(from)?.flatten() {
        let path = e.path();
        if path.is_dir() {
            folder(&path)?;
        } else if path.extension().is_some_and(|e| e == "o") {
            let program = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            // "netd@mainline.o" and the like share their tables' names
            let program = program.split('@').next().unwrap_or_default();
            for (name, about) in tables(&fs::read(&path)?).unwrap_or_default() {
                let about = about.map(u32::to_le_bytes).concat();
                let to = format!("{TO}/map_{program}_{name}");
                fs::write(&to, about)?;
                fs::set_permissions(&to, std::os::unix::fs::PermissionsExt::from_mode(0o666))?;
            }
        }
    }
    Ok(())
}

pub fn write() -> Result<()> {
    fs::create_dir(TO)?;
    folder(Path::new(FROM))
}
