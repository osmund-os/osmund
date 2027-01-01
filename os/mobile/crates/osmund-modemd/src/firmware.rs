//! What has to hold about the modem's memory and firmware before anything of Google's runs on them.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use md5::Md5;
use sha2::{Digest, Sha256};

use crate::store::hex;

fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

/// Partitions that hold the modem's memory and firmware. Nothing on this phone may write them.
pub const PROTECTED: [&str; 5] = ["efs", "efs_backup", "modem_userdata", "modem_a", "modem_b"];

/// The kernel's name of a partition, like sda5.
pub fn partition(root: &Path, name: &str) -> io::Result<String> {
    let want = format!("PARTNAME={name}");
    fs::read_dir(root.join("sys/class/block"))?
        .flatten()
        .find(|d| {
            fs::read_to_string(d.path().join("uevent")).is_ok_and(|t| t.lines().any(|l| l == want))
        })
        .map(|d| d.file_name().to_string_lossy().into_owned())
        .ok_or_else(|| wrong(format!("there is no partition {name}")))
}

/// The stored checksum of a partition, from `<sha256>  <name>.img` lines.
pub fn stored_sum(sums: &str, name: &str) -> Option<String> {
    let file = format!("{name}.img");
    sums.lines().find_map(|l| {
        let (sum, of) = l.split_once(char::is_whitespace)?;
        let good = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        (good && of.trim().trim_start_matches('*') == file).then(|| sum.to_lowercase())
    })
}

/// Copies all of `from` and returns the checksum of what was copied.
pub fn copy(mut from: impl Read, mut to: impl Write) -> io::Result<String> {
    let mut sum = Sha256::new();
    let mut raw = vec![0; 4 << 20];
    loop {
        let n = from.read(&mut raw)?;
        if n == 0 {
            to.flush()?;
            return Ok(hex(&sum.finalize()));
        }
        sum.update(&raw[..n]);
        to.write_all(&raw[..n])?;
    }
}

/// The modem's memory carries checksums of its own, and the file server crashes the modem when one is
/// wrong.
pub fn memory_sound(efs: &Path, backup: &Path) -> io::Result<()> {
    for path in [
        efs.join("nv_normal.bin"),
        efs.join("nv_protected.bin"),
        backup.join("nv_protected.bak"),
    ] {
        let mut sum = Md5::new();
        sum.update(fs::read(&path)?);
        sum.update(b"Samsung_SIT_RIL");
        let mut stored = path.clone().into_os_string();
        stored.push(".md5");
        if hex(&sum.finalize()) != fs::read_to_string(stored)?.trim() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            return Err(wrong(format!(
                "the checksum inside the modem's {name} is wrong"
            )));
        }
    }
    Ok(())
}

/// The firmware's version, from the list of contents at its front. The file server clears the modem's
/// memory when it is told another one, so it is read the way that server reads it: from the last entry to
/// the first.
pub fn version(firmware: &mut (impl Read + Seek)) -> io::Result<String> {
    let bad = || wrong("the modem's firmware has no readable version");
    let mut toc = [0; 512];
    firmware.read_exact(&mut toc)?;
    let word = |at: usize| u32::from_le_bytes([toc[at], toc[at + 1], toc[at + 2], toc[at + 3]]);
    let last = word(28).saturating_add(1) as usize;
    if &toc[..4] != b"TOC\0" || !(1..=15).contains(&last) {
        return Err(bad());
    }
    for i in (1..=last).rev().map(|i| i * 32) {
        let skip = match &toc[i..i + 12] {
            n if n.starts_with(b"GVERSION\0") => 0,
            n if n.starts_with(b"INFO\0") => 20,
            _ => continue,
        };
        let (from, size) = (word(i + 12), word(i + 20));
        if from == 0 || size == 0 {
            return Err(bad());
        }
        firmware.seek(SeekFrom::Start(u64::from(from) + skip))?;
        let mut text = Vec::new();
        firmware.take(size.min(31).into()).read_to_end(&mut text)?;
        let text = text.split(|b| *b == 0).next().unwrap_or(&[]);
        let text = std::str::from_utf8(text).map_err(|_| bad())?;
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(bad());
        }
        return Ok(text.into());
    }
    Err(bad())
}

/// Finds a protected partition, makes sure that it is read-only and not in use, and opens it for reading.
pub fn protected(root: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    let kernel = partition(root, name)?;
    let device = root.join("dev").join(&kernel);
    let mounts = fs::read_to_string(root.join("proc/self/mounts"))?;
    if mounts
        .lines()
        .any(|l| l.split(' ').next() == Some(&*format!("/dev/{kernel}")))
    {
        return Err(wrong(format!("the partition {name} is in use")));
    }
    let ro = root.join("sys/class/block").join(&kernel).join("ro");
    if fs::read_to_string(ro)?.trim() != "1" {
        return Err(wrong(format!("the partition {name} can be written to")));
    }
    Ok((File::open(&device)?, device))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    pub fn toc(entries: &[(&str, u32, u32)]) -> Vec<u8> {
        let mut b = vec![0; 4096];
        b[..3].copy_from_slice(b"TOC");
        b[28..32].copy_from_slice(&(entries.len() as u32 - 1).to_le_bytes());
        for (i, (name, from, size)) in entries.iter().enumerate() {
            let at = (i + 1) * 32;
            b[at..at + name.len()].copy_from_slice(name.as_bytes());
            b[at + 12..at + 16].copy_from_slice(&from.to_le_bytes());
            b[at + 20..at + 24].copy_from_slice(&size.to_le_bytes());
        }
        b
    }

    #[test]
    fn the_firmware_says_its_version() {
        let mut b = toc(&[("BOOT", 512, 10), ("GVERSION", 1024, 64), ("NV", 0, 0)]);
        b[1024..1034].copy_from_slice(b"g5123b-1-2");
        assert_eq!(version(&mut Cursor::new(&b)).unwrap(), "g5123b-1-2");
        assert!(version(&mut Cursor::new(vec![0; 600])).is_err());
        assert!(version(&mut Cursor::new(toc(&[("BOOT", 512, 10)]))).is_err());
    }

    #[test]
    fn a_checksum_is_found_and_a_copy_is_summed() {
        let sum = "A".repeat(64);
        let sums = format!(
            "{sum}  efs.img\n{} *modem_a.img\nshort x.img\n",
            "b".repeat(64)
        );
        assert_eq!(stored_sum(&sums, "efs"), Some("a".repeat(64)));
        assert_eq!(stored_sum(&sums, "modem_a"), Some("b".repeat(64)));
        assert_eq!(stored_sum(&sums, "efs_backup"), None);
        assert_eq!(stored_sum(&sums, "x"), None);
        let mut to = Vec::new();
        let got = copy(&b"abc"[..], &mut to).unwrap();
        assert!(got.starts_with("ba7816bf") && to == b"abc");
    }

    #[test]
    fn damaged_modem_memory_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["nv_normal.bin", "nv_protected.bin", "nv_protected.bak"] {
            fs::write(dir.path().join(name), name).unwrap();
            let mut sum = Md5::new();
            sum.update(format!("{name}Samsung_SIT_RIL"));
            fs::write(dir.path().join(format!("{name}.md5")), hex(&sum.finalize())).unwrap();
        }
        assert!(memory_sound(dir.path(), dir.path()).is_ok());
        fs::write(dir.path().join("nv_protected.bin"), "x").unwrap();
        assert!(memory_sound(dir.path(), dir.path()).is_err());
    }

    #[test]
    fn a_writable_or_mounted_partition_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let part = root.join("sys/class/block/sda5");
        for d in [&part, &root.join("dev"), &root.join("proc/self")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(part.join("uevent"), "MAJOR=8\nPARTNAME=efs\n").unwrap();
        fs::write(part.join("ro"), "1\n").unwrap();
        fs::write(root.join("dev/sda5"), "x").unwrap();
        fs::write(root.join("proc/self/mounts"), "/dev/sda50 / ext4 rw 0 0\n").unwrap();
        assert!(protected(root, "efs").is_ok());
        assert!(protected(root, "efs_backup").is_err());
        fs::write(part.join("ro"), "0\n").unwrap();
        assert!(protected(root, "efs").is_err());
        fs::write(part.join("ro"), "1\n").unwrap();
        fs::write(
            root.join("proc/self/mounts"),
            "/dev/sda5 /mnt ext4 ro 0 0\n",
        )
        .unwrap();
        assert!(protected(root, "efs").is_err());
    }
}
