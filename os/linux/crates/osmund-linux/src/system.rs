//! Real Ubuntu 26.04 LTS host introspection with injectable filesystem roots (`LinuxPaths`)
//! so every probe, Snapper parser, and CE+ v3.3.1 control check is 100% testable offline.

use std::fs;
use std::path::{Path, PathBuf};

use osmund_core::SystemSnapshot;

/// Filesystem roots inspected by `LinuxAdapter`, `LinuxDoctor`, and `SecurityAuditor`.
#[derive(Debug, Clone)]
pub struct LinuxPaths {
    pub state_dir: PathBuf,
    pub etc_dir: PathBuf,
    pub proc_dir: PathBuf,
    pub sys_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub snapshots_dir: PathBuf,
}

impl Default for LinuxPaths {
    fn default() -> Self {
        Self::system()
    }
}

impl LinuxPaths {
    pub fn system() -> Self {
        Self {
            state_dir: PathBuf::from("/var/lib/osmund"),
            etc_dir: PathBuf::from("/etc"),
            proc_dir: PathBuf::from("/proc"),
            sys_dir: PathBuf::from("/sys"),
            runtime_dir: PathBuf::from("/run/osmund"),
            snapshots_dir: PathBuf::from("/.snapshots"),
        }
    }

    pub fn rooted(root: impl AsRef<Path>) -> Self {
        let r = root.as_ref();
        Self {
            state_dir: r.join("var/lib/osmund"),
            etc_dir: r.join("etc"),
            proc_dir: r.join("proc"),
            sys_dir: r.join("sys"),
            runtime_dir: r.join("run/osmund"),
            snapshots_dir: r.join(".snapshots"),
        }
    }

    pub fn has_etc(&self, rel: &str) -> bool {
        self.etc_dir.join(rel).is_file()
    }

    pub fn read_etc(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.etc_dir.join(rel)).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsReleaseInfo {
    pub id: String,
    pub version_id: String,
    pub pretty_name: String,
}

impl OsReleaseInfo {
    pub fn is_genuine_ubuntu_2604(&self) -> bool {
        self.id.eq_ignore_ascii_case("ubuntu") && self.version_id == "26.04"
    }
}

/// Parses `/etc/os-release` key=value pairs without external dependencies.
pub fn parse_os_release(raw: &str) -> OsReleaseInfo {
    let mut id = String::new();
    let mut version_id = String::new();
    let mut pretty_name = String::new();

    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
        match k.trim() {
            "ID" => id = val,
            "VERSION_ID" => version_id = val,
            "PRETTY_NAME" => pretty_name = val,
            _ => {}
        }
    }

    OsReleaseInfo {
        id,
        version_id,
        pretty_name,
    }
}

/// Parses `/proc/meminfo` and returns `(total_mb, used_mb)` using `MemTotal` and `MemAvailable`.
pub fn parse_meminfo_mb(raw: &str) -> (u64, u64) {
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    let mut free_kb: u64 = 0;

    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val_str) = parts.next() else { continue };
        let Ok(val) = val_str.parse::<u64>() else { continue };
        match key {
            "MemTotal:" => total_kb = val,
            "MemAvailable:" => avail_kb = val,
            "MemFree:" => free_kb = val,
            _ => {}
        }
    }

    let eff_avail = if avail_kb > 0 { avail_kb } else { free_kb };
    let used_kb = total_kb.saturating_sub(eff_avail);
    (total_kb / 1024, used_kb / 1024)
}

/// Extracts `<tag>value</tag>` from a Snapper `info.xml` document.
fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// Parses a Snapper `/.snapshots/<id>/info.xml` file into a canonical `SystemSnapshot`.
pub fn parse_snapper_info_xml(fallback_id: &str, xml: &str) -> Option<SystemSnapshot> {
    let num = extract_xml_tag(xml, "num").unwrap_or_else(|| fallback_id.to_string());
    if num.is_empty() {
        return None;
    }
    let date = extract_xml_tag(xml, "date").unwrap_or_else(|| "unknown".to_string());
    let description = extract_xml_tag(xml, "description").unwrap_or_default();
    Some(SystemSnapshot {
        id: format!("snapper-{num}"),
        created_utc: date,
        description,
    })
}

/// Reads all Btrfs/Snapper snapshots present under `snapshots_dir` (`<id>/info.xml`).
pub fn read_snapper_snapshots(snapshots_dir: &Path) -> Vec<SystemSnapshot> {
    let Ok(entries) = fs::read_dir(snapshots_dir) else {
        return Vec::new();
    };
    let mut numbered: Vec<(u64, SystemSnapshot)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        let info_path = path.join("info.xml");
        let Ok(xml) = fs::read_to_string(&info_path) else {
            continue;
        };
        if let Some(snap) = parse_snapper_info_xml(&dir_name, &xml) {
            let sort_key = dir_name.parse::<u64>().unwrap_or(u64::MAX);
            numbered.push((sort_key, snap));
        }
    }
    numbered.sort_by_key(|(k, _)| *k);
    numbered.into_iter().map(|(_, s)| s).collect()
}

/// Live Linux workstation telemetry snapshot probed from `LinuxPaths`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostProbe {
    pub hostname: String,
    pub total_ram_mb: u64,
    pub used_ram_mb: u64,
    pub os_release: OsReleaseInfo,
    pub firewall_enabled: bool,
    pub luks_configured: bool,
    pub apparmor_enabled: bool,
    pub telemetry_pinned_out: bool,
    pub unattended_upgrades_osmund: bool,
    pub audit_rules_present: bool,
    pub btrfs_snapper_hook_present: bool,
}

impl HostProbe {
    pub fn inspect(paths: &LinuxPaths) -> Self {
        let hostname = paths
            .read_etc("hostname")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "osmund-linux".to_string());

        let (total_ram_mb, used_ram_mb) = fs::read_to_string(paths.proc_dir.join("meminfo"))
            .map(|raw| parse_meminfo_mb(&raw))
            .unwrap_or((0, 0));

        let os_release = paths
            .read_etc("os-release")
            .map(|raw| parse_os_release(&raw))
            .unwrap_or_else(|| OsReleaseInfo {
                id: "unknown".into(),
                version_id: "unknown".into(),
                pretty_name: "Unknown Linux".into(),
            });

        let ufw_enabled = paths
            .read_etc("ufw/ufw.conf")
            .map(|s| {
                s.lines()
                    .any(|l| l.trim().eq_ignore_ascii_case("ENABLED=yes"))
            })
            .unwrap_or(false);
        let firewall_enabled = ufw_enabled
            || paths.has_etc("sysctl.d/99-obuntu-ceplus.conf")
            || paths.has_etc("sysctl.d/99-osmund-ceplus.conf");

        let luks_configured = paths
            .read_etc("crypttab")
            .map(|s| {
                s.lines().any(|l| {
                    let t = l.trim();
                    !t.is_empty() && !t.starts_with('#')
                })
            })
            .unwrap_or(false);

        let apparmor_sys = fs::read_to_string(paths.sys_dir.join("module/apparmor/parameters/enabled"))
            .map(|s| s.trim().eq_ignore_ascii_case("Y"))
            .unwrap_or(false);
        let apparmor_profiles = paths.has_etc("apparmor.d/obuntu.ffmpeg")
            || paths.has_etc("apparmor.d/obuntu.mpv");
        let apparmor_enabled = apparmor_sys || apparmor_profiles;

        let telemetry_pinned_out = paths.has_etc("apt/preferences.d/99-obuntu-no-telemetry")
            || paths.has_etc("apt/preferences.d/99-osmund-no-telemetry");

        let unattended_upgrades_osmund = paths
            .read_etc("apt/apt.conf.d/51obuntu-instant-upgrades")
            .or_else(|| paths.read_etc("apt/apt.conf.d/51osmund-instant-upgrades"))
            .map(|s| s.contains("osmund.uk"))
            .unwrap_or(false);

        let audit_rules_present = paths.has_etc("audit/rules.d/99-obuntu-ceplus.rules")
            || paths.has_etc("audit/rules.d/99-osmund-ceplus.rules");

        let btrfs_snapper_hook_present = paths.has_etc("grub.d/41_obuntu_snapshots")
            || paths.has_etc("apt/apt.conf.d/80obuntu-snapper");

        Self {
            hostname,
            total_ram_mb,
            used_ram_mb,
            os_release,
            firewall_enabled,
            luks_configured,
            apparmor_enabled,
            telemetry_pinned_out,
            unattended_upgrades_osmund,
            audit_rules_present,
            btrfs_snapper_hook_present,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_and_os_release_accurately() {
        let mem = "MemTotal:       32768000 kB\nMemFree:        10000000 kB\nMemAvailable:   32000000 kB\n";
        let (total, used) = parse_meminfo_mb(mem);
        assert_eq!(total, 32000);
        assert_eq!(used, 750);

        let osr = parse_os_release(
            "NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"26.04\"\nPRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\n",
        );
        assert!(osr.is_genuine_ubuntu_2604());
        assert_eq!(osr.pretty_name, "Ubuntu 26.04.1 LTS");
    }

    #[test]
    fn parses_snapper_info_xml_cleanly() {
        let xml = r#"<?xml version="1.0"?>
<snapshot>
  <type>pre</type>
  <num>42</num>
  <date>2026-12-29 14:00:00</date>
  <description>apt upgrade osmund-workstation</description>
</snapshot>"#;
        let snap = parse_snapper_info_xml("42", xml).unwrap();
        assert_eq!(snap.id, "snapper-42");
        assert_eq!(snap.created_utc, "2026-12-29 14:00:00");
        assert_eq!(snap.description, "apt upgrade osmund-workstation");
    }
}
