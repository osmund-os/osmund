//! What a sandbox is allowed to be. Everything here is checked before the kernel is asked for anything.

use std::path::{Component, Path, PathBuf};

/// Android gives user 0 the ids 0 to 99999 (isolated services sit at 90000 and up), so the usual
/// 65536 ids of a Linux container are not enough.
pub const ID_COUNT: u32 = 100_000;

/// First host id. Above the range systemd hands to its own containers (524288 to 1879048191) and
/// below the one it keeps for foreign images (2147352576 and up).
pub const DEFAULT_ID_BASE: u32 = 1_900_000_000;

/// Host folders that must never be the image, the data or anything above or below them.
const NEVER: &[&str] = &[
    "/home", "/root", "/etc", "/boot", "/proc", "/sys", "/dev", "/usr",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub name: String,
    /// The Android system, read only.
    pub image: PathBuf,
    /// Becomes /data. The only thing that is kept.
    pub data: PathBuf,
    pub id_base: u32,
    pub memory_max_mb: u64,
    pub pids_max: u32,
    /// One Wayland socket, made by the window bridge. Never the compositor's own.
    pub window_socket: Option<PathBuf>,
}

impl Policy {
    pub fn new(name: &str, image: &Path, data: &Path) -> Self {
        Self {
            name: name.into(),
            image: image.into(),
            data: data.into(),
            id_base: DEFAULT_ID_BASE,
            memory_max_mb: 4096,
            pids_max: 4096,
            window_socket: None,
        }
    }

    pub fn check(&self) -> Result<(), String> {
        check_name(&self.name)?;
        check_folder("image", &self.image)?;
        check_folder("data", &self.data)?;
        if self.image.starts_with(&self.data) || self.data.starts_with(&self.image) {
            return Err("image and data must not be inside each other".into());
        }
        if let Some(s) = &self.window_socket {
            check_plain("window socket", s)?;
        }
        if self.id_base < 524_288 || self.id_base.checked_add(ID_COUNT).is_none() {
            return Err(format!("id base {} would overlap real users", self.id_base));
        }
        if self.memory_max_mb < 256 {
            return Err("memory limit is below 256 MB".into());
        }
        if self.pids_max < 16 {
            return Err("process limit is below 16".into());
        }
        Ok(())
    }

    /// Refuses a range that a real user, or somebody's /etc/subuid entry, already has.
    pub fn check_ids(&self, passwd: &str, subuid: &str) -> Result<(), String> {
        let (from, to) = (self.id_base as u64, self.id_base as u64 + ID_COUNT as u64);
        let field = |line: &str, n: usize| {
            line.split(':')
                .nth(n)
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        for line in passwd.lines() {
            if field(line, 2).is_some_and(|id| (from..to).contains(&id)) {
                return Err(format!("ids are taken by a user: {line}"));
            }
        }
        for line in subuid.lines() {
            if let (Some(start), Some(count)) = (field(line, 1), field(line, 2)) {
                if start < to && from < start.saturating_add(count) {
                    return Err(format!("ids are taken in subuid/subgid: {line}"));
                }
            }
        }
        Ok(())
    }
}

/// Names become folder names in /run and in the control group tree.
pub fn check_name(name: &str) -> Result<(), String> {
    let good = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-');
    if good {
        Ok(())
    } else {
        Err(format!("bad sandbox name: {name:?}"))
    }
}

fn check_plain(what: &str, p: &Path) -> Result<(), String> {
    let plain = p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if plain {
        Ok(())
    } else {
        Err(format!(
            "{what} must be a full path without ..: {}",
            p.display()
        ))
    }
}

fn check_folder(what: &str, p: &Path) -> Result<(), String> {
    check_plain(what, p)?;
    if p == Path::new("/") || NEVER.iter().any(|n| p.starts_with(n)) {
        return Err(format!("{what} cannot be {}", p.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Policy {
        Policy::new(
            "apps",
            Path::new("/var/lib/osmund/android/image"),
            Path::new("/var/lib/osmund/android/data"),
        )
    }

    #[test]
    fn the_default_is_accepted() {
        ok().check().unwrap();
    }

    #[test]
    fn host_folders_are_refused() {
        for bad in [
            "/",
            "/home/me",
            "/root",
            "/etc",
            "/dev/x",
            "relative",
            "/var/../home/me",
        ] {
            let mut p = ok();
            p.data = bad.into();
            assert!(p.check().is_err(), "data {bad}");
            let mut p = ok();
            p.image = bad.into();
            assert!(p.check().is_err(), "image {bad}");
        }
    }

    #[test]
    fn image_and_data_stay_apart() {
        let mut p = ok();
        p.data = p.image.join("data");
        assert!(p.check().is_err());
    }

    #[test]
    fn names_cannot_leave_their_folder() {
        for bad in ["", "..", "a/b", "-x", "A", "a b", &"a".repeat(33)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ids_never_overlap_real_users() {
        let mut p = ok();
        for bad in [0, 1000, 100_000, u32::MAX - 5] {
            p.id_base = bad;
            assert!(p.check().is_err(), "{bad}");
        }
        let p = ok();
        p.check_ids("root:x:0:0::/root:/bin/sh\n", "phone:100000:65536\n")
            .unwrap();
        assert!(p
            .check_ids(&format!("x:x:{}:0::/:/x", DEFAULT_ID_BASE + 5), "")
            .is_err());
        assert!(p
            .check_ids("", &format!("x:{}:10", DEFAULT_ID_BASE - 5))
            .is_err());
        p.check_ids("", &format!("x:{}:5", DEFAULT_ID_BASE - 5))
            .unwrap();
    }
}
