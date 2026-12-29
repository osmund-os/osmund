//! Ubuntu 26.04 LTS minimal agent-only delta definitions and resource budgets.
//!
//! OSmund Headless runs on untouched Ubuntu 26.04 LTS with zero GUI/compositor
//! packages, zero telemetry daemons, and an idle memory budget under 400 MB.

/// Target Ubuntu LTS release for OSmund Headless.
pub const TARGET_UBUNTU_VERSION: &str = "26.04";

/// Target idle RAM ceiling in MiB for a headless agent node.
pub const IDLE_RAM_BUDGET_MB: u64 = 400;

/// Severe idle RAM threshold in MiB indicating unintended services or leaks.
pub const IDLE_RAM_CRITICAL_MB: u64 = 600;

/// `systemd-oomd` / cgroup `MemoryLow` protection floor for the primary agent daemon.
pub const AGENT_DAEMON_MEMORY_LOW_MB: u64 = 512;

/// Minimum `fs.inotify.max_user_watches` for multi-repo concurrent AI agents.
pub const INOTIFY_MAX_USER_WATCHES: u64 = 524_288;

/// Minimum `fs.inotify.max_user_instances` for concurrent agent watchers.
pub const INOTIFY_MAX_USER_INSTANCES: u64 = 1_024;

/// Security update check & apply cadence (hours).
pub const SECURITY_UPDATE_INTERVAL_HOURS: u32 = 4;

/// Disk usage warning threshold (%).
pub const DISK_WARN_PERCENT: u8 = 85;

/// Disk usage critical threshold (%).
pub const DISK_CRITICAL_PERCENT: u8 = 92;

/// Minimal Ubuntu 26.04 LTS APT packages required on every OSmund Headless node.
pub const REQUIRED_AGENT_PACKAGES: &[&str] = &[
    "bubblewrap",
    "podman",
    "uidmap",
    "slirp4netns",
    "nftables",
    "ufw",
    "openssh-server",
    "unattended-upgrades",
    "btrfs-progs",
    "systemd-oomd",
    "ripgrep",
    "fd-find",
    "jq",
    "bat",
    "git",
    "curl",
    "ca-certificates",
    "tmux",
];

/// Optional APT packages installed on bare-metal spare-PC targets for LUKS2 + TPM2 unlock.
pub const OPTIONAL_BARE_METAL_PACKAGES: &[&str] =
    &["cryptsetup", "clevis", "clevis-tpm2", "clevis-initramfs"];

/// GUI and display-server packages that MUST NOT be installed on a headless node.
pub const FORBIDDEN_GUI_PACKAGES: &[&str] = &[
    "hyprland",
    "quickshell",
    "xorg",
    "xserver-xorg",
    "gdm3",
    "sddm",
    "lightdm",
    "ubuntu-desktop",
    "ubuntu-desktop-minimal",
    "wayland-sessions",
    "kwin-wayland",
    "mutter",
];

/// Telemetry and bloat packages removed/blocked to preserve CE+ ZeroTelemetry compliance.
pub const FORBIDDEN_TELEMETRY_PACKAGES: &[&str] = &[
    "ubuntu-report",
    "popularity-contest",
    "whoopsie",
    "apport",
    "motd-news",
    "snapd",
];

/// Power-management systemd targets masked so headless nodes never suspend mid-run.
pub const MASKED_POWER_TARGETS: &[&str] = &[
    "sleep.target",
    "suspend.target",
    "hibernate.target",
    "hybrid-sleep.target",
];

/// Non-essential desktop/server bloat systemd units masked on headless agent nodes to cut
/// idle RAM well below 400 MB (~150-210 MB) and achieve <5 s cold boot.
pub const DISABLED_BLOAT_UNITS: &[&str] = &[
    "ModemManager.service",
    "avahi-daemon.service",
    "bluetooth.service",
    "cups.service",
    "cups-browsed.service",
    "fwupd.service",
    "multipathd.service",
    "packagekit.service",
    "udisks2.service",
];

/// Target cold-boot budget (seconds) from kernel handoff to `multi-user.target`.
pub const BOOT_TIME_BUDGET_SECS: u32 = 5;

/// Bounded `journald` persistent disk cap (MiB).
pub const JOURNALD_MAX_DISK_MB: u32 = 128;

/// Bounded `journald` runtime RAM cap (MiB).
pub const JOURNALD_MAX_RAM_MB: u32 = 32;

/// Kernel command-line flags optimizing bare-metal boot latency & compressed swap (`noresume`
/// skips initramfs hibernation scan; `zswap` uses `zstd` + `zsmalloc`).
pub const BOOT_KERNEL_CMDLINE_OPTS: &[&str] = &[
    "quiet",
    "noresume",
    "zswap.enabled=1",
    "zswap.compressor=zstd",
    "zswap.zpool=zsmalloc",
    "zswap.max_pool_percent=25",
];

/// Fast single-pass zero-allocation check for whether `installed` contains any forbidden
/// GUI/compositor OR telemetry package.
#[inline]
pub fn has_any_forbidden_package(installed: &[String]) -> bool {
    for pkg in installed {
        let len = pkg.len();
        let b0 = pkg
            .as_bytes()
            .first()
            .copied()
            .unwrap_or(0)
            .to_ascii_lowercase();
        for &bad in FORBIDDEN_GUI_PACKAGES {
            if len == bad.len() && b0 == bad.as_bytes()[0] && pkg.eq_ignore_ascii_case(bad) {
                return true;
            }
        }
        for &bad in FORBIDDEN_TELEMETRY_PACKAGES {
            if len == bad.len() && b0 == bad.as_bytes()[0] && pkg.eq_ignore_ascii_case(bad) {
                return true;
            }
        }
    }
    false
}

/// Fast zero-allocation check for whether any package in `installed` matches `disallowed`.
#[inline]
pub fn has_any_matching_package(installed: &[String], disallowed: &[&str]) -> bool {
    for pkg in installed {
        let len = pkg.len();
        let b0 = pkg
            .as_bytes()
            .first()
            .copied()
            .unwrap_or(0)
            .to_ascii_lowercase();
        for &bad in disallowed {
            if len == bad.len()
                && b0 == bad.as_bytes()[0].to_ascii_lowercase()
                && pkg.eq_ignore_ascii_case(bad)
            {
                return true;
            }
        }
    }
    false
}

/// Returns all installed packages that violate the zero-GUI headless policy.
pub fn find_forbidden_gui(installed: &[String]) -> Vec<String> {
    find_matching_packages(installed, FORBIDDEN_GUI_PACKAGES)
}

/// Returns all installed packages that violate the zero-telemetry policy.
pub fn find_forbidden_telemetry(installed: &[String]) -> Vec<String> {
    find_matching_packages(installed, FORBIDDEN_TELEMETRY_PACKAGES)
}

/// Returns required minimal agent packages missing from the installed set.
pub fn find_missing_required(installed: &[String]) -> Vec<String> {
    REQUIRED_AGENT_PACKAGES
        .iter()
        .filter(|&&req| {
            !installed
                .iter()
                .any(|pkg| pkg.len() == req.len() && pkg.eq_ignore_ascii_case(req))
        })
        .map(|req| (*req).to_string())
        .collect()
}

/// Returns `true` when idle RAM is within the `<400 MB` OSmund Headless budget.
#[inline]
pub fn is_within_ram_budget(idle_ram_mb: u64) -> bool {
    idle_ram_mb <= IDLE_RAM_BUDGET_MB
}

fn find_matching_packages(installed: &[String], disallowed: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for pkg in installed {
        let len = pkg.len();
        if disallowed
            .iter()
            .any(|&bad| len == bad.len() && pkg.eq_ignore_ascii_case(bad))
        {
            found.push(pkg.clone());
        }
    }
    if found.len() > 1 {
        found.sort();
        found.dedup();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gui_and_telemetry_violations() {
        let installed: Vec<String> = vec![
            "bubblewrap".into(),
            "hyprland".into(),
            "whoopsie".into(),
            "quickshell".into(),
            "snapd".into(),
        ];
        assert_eq!(
            find_forbidden_gui(&installed),
            vec!["hyprland", "quickshell"]
        );
        assert_eq!(
            find_forbidden_telemetry(&installed),
            vec!["snapd", "whoopsie"]
        );
    }

    #[test]
    fn detects_missing_required_packages() {
        let installed: Vec<String> = REQUIRED_AGENT_PACKAGES
            .iter()
            .filter(|p| **p != "bubblewrap" && **p != "tmux")
            .map(|p| (*p).to_string())
            .collect();
        assert_eq!(
            find_missing_required(&installed),
            vec!["bubblewrap", "tmux"]
        );
    }

    #[test]
    fn ram_budget_checks_ceiling() {
        assert!(is_within_ram_budget(280));
        assert!(is_within_ram_budget(400));
        assert!(!is_within_ram_budget(401));
    }
}
