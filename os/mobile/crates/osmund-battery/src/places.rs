//! Where everything is. Tests put the whole tree somewhere else with `OSMUND_BATTERY_ROOT`.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Places {
    /// The kernel's control groups
    pub groups: PathBuf,
    pub processor: PathBuf,
    pub display: PathBuf,
    pub supplies: PathBuf,
    /// Shared state of the phone's own services
    pub run: PathBuf,
    /// The session's private folder
    pub session: PathBuf,
    /// Kept over a restart
    pub kept: PathBuf,
    pub settings: PathBuf,
    pub boot: PathBuf,
    /// The person's own settings folder
    pub config: PathBuf,
    /// Folders with .desktop files
    pub apps: Vec<PathBuf>,
}

impl Places {
    pub fn here() -> Self {
        let root = env::var_os("OSMUND_BATTERY_ROOT").map(PathBuf::from);
        Self::under(root.as_deref())
    }

    pub fn under(root: Option<&Path>) -> Self {
        let at = |path: &str| root.map_or_else(|| Path::new("/").join(path), |r| r.join(path));
        let home = env::var_os("HOME").map_or_else(|| PathBuf::from("/nonexistent"), PathBuf::from);
        let home = root.map_or(home, |r| r.join("home"));
        Self {
            groups: at("sys/fs/cgroup"),
            processor: at("sys/devices/system/cpu/cpufreq"),
            display: at("sys/module/gs_decon/parameters/screen_off"),
            supplies: at("sys/class/power_supply"),
            run: at("run/osmund"),
            session: at("run/osmund-phone"),
            kept: at("var/lib/osmund/battery-use.json"),
            settings: at("etc/osmund/mobile/battery.conf"),
            boot: at("proc/sys/kernel/random/boot_id"),
            config: home.join(".config/osmund"),
            apps: vec![
                home.join(".local/share/applications"),
                at("usr/local/share/applications"),
                at("usr/share/applications"),
            ],
        }
    }

    pub fn now(&self) -> PathBuf {
        self.run.join("battery-use.json")
    }

    pub fn buttons(&self) -> PathBuf {
        self.run.join("buttons.json")
    }
}

/// A number from a file the kernel keeps.
pub fn number(path: &Path) -> Option<i64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Swapped in whole, so nobody reads half of it. `like` is whose it should be.
pub fn replace(path: &Path, text: &str, like: Option<&Path>) -> io::Result<()> {
    use std::os::unix::fs::{chown, MetadataExt, OpenOptionsExt};
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    if let Some(m) = like.and_then(|l| fs::metadata(l).ok()) {
        let _ = chown(&new, Some(m.uid()), Some(m.gid()));
    }
    fs::rename(&new, path)
}
