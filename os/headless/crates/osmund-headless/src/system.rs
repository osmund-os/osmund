//! Host telemetry inspection (`SystemState`, `LinuxSystemInspector`, `SyntheticSystemInspector`).
//!
//! Uses pure-Rust `/proc`, `/sys`, and `/etc` readers on Linux with a deterministic
//! `SyntheticSystemInspector` for cross-platform tests and dry-run planning.

use std::fs;
use std::path::Path;

use osmund_core::SystemSnapshot;

use crate::delta::{
    AGENT_DAEMON_MEMORY_LOW_MB, INOTIFY_MAX_USER_WATCHES, REQUIRED_AGENT_PACKAGES,
    TARGET_UBUNTU_VERSION,
};
use crate::lifecycle::{ActiveAgentLease, RebootState};
use crate::network::{parse_proc_net_tcp, parse_proc_net_tcp6, ListeningSocket, SocketProtocol};

/// Point-in-time observable state of an OSmund Headless node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemState {
    pub hostname: String,
    pub os_version: String,
    pub arch: String,
    pub idle_ram_mb: u64,
    pub total_ram_mb: u64,
    pub disk_usage_percent: u8,
    pub installed_packages: Vec<String>,
    pub listening_sockets: Vec<ListeningSocket>,
    pub firewall_default_deny: bool,
    pub tailscale_connected: bool,
    pub tailscale_ip: Option<String>,
    pub sshd_hardened: bool,
    pub luks2_enabled: bool,
    pub tpm2_clevis_bound: bool,
    pub unattended_upgrades_enabled: bool,
    pub bwrap_available: bool,
    pub rootless_podman_ready: bool,
    pub inotify_max_user_watches: u64,
    pub zswap_enabled: bool,
    pub sleep_targets_masked: bool,
    pub oomd_memory_low_mb: u64,
    pub failed_systemd_units: Vec<String>,
    pub oom_kill_events: u32,
    pub active_leases: Vec<ActiveAgentLease>,
    pub reboot_state: RebootState,
    pub snapshots: Vec<SystemSnapshot>,
}

impl SystemState {
    /// Returns a fully CE+ v3.3.1 compliant Ubuntu 26.04 LTS headless baseline state
    /// for deterministic modelling, testing, and dry-run validation.
    pub fn compliant_default(hostname: impl Into<String>, idle_ram_mb: u64) -> Self {
        let ts_ip = "100.64.0.10".to_string();
        Self {
            hostname: hostname.into(),
            os_version: TARGET_UBUNTU_VERSION.into(),
            arch: std::env::consts::ARCH.into(),
            idle_ram_mb,
            total_ram_mb: 8_192,
            disk_usage_percent: 24,
            installed_packages: REQUIRED_AGENT_PACKAGES
                .iter()
                .map(|p| (*p).to_string())
                .collect(),
            listening_sockets: vec![
                ListeningSocket {
                    protocol: SocketProtocol::Tcp,
                    address: ts_ip.clone(),
                    port: 22,
                    process: Some("sshd".into()),
                },
                ListeningSocket {
                    protocol: SocketProtocol::Tcp,
                    address: "127.0.0.1".into(),
                    port: 19_222,
                    process: Some("osmund-mcp".into()),
                },
            ],
            firewall_default_deny: true,
            tailscale_connected: true,
            tailscale_ip: Some(ts_ip),
            sshd_hardened: true,
            luks2_enabled: true,
            tpm2_clevis_bound: false,
            unattended_upgrades_enabled: true,
            bwrap_available: true,
            rootless_podman_ready: true,
            inotify_max_user_watches: INOTIFY_MAX_USER_WATCHES,
            zswap_enabled: true,
            sleep_targets_masked: true,
            oomd_memory_low_mb: AGENT_DAEMON_MEMORY_LOW_MB,
            failed_systemd_units: Vec::new(),
            oom_kill_events: 0,
            active_leases: Vec::new(),
            reboot_state: RebootState::default(),
            snapshots: Vec::new(),
        }
    }
}

/// Abstraction over live Linux inspection and deterministic synthetic states.
pub trait SystemInspector {
    fn inspect(&self) -> Result<SystemState, String>;
}

/// Deterministic in-memory inspector used by tests and dry-run plans.
#[derive(Debug, Clone)]
pub struct SyntheticSystemInspector {
    state: SystemState,
}

impl SyntheticSystemInspector {
    pub fn new(state: SystemState) -> Self {
        Self { state }
    }
}

impl SystemInspector for SyntheticSystemInspector {
    fn inspect(&self) -> Result<SystemState, String> {
        Ok(self.state.clone())
    }
}

/// Live read-only Linux host inspector reading `/proc`, `/sys`, and `/etc` with zero `unsafe`.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxSystemInspector;

impl LinuxSystemInspector {
    pub fn inspect_host() -> SystemState {
        let hostname = fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "osmund-headless".into());

        let os_version = fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|s| parse_os_release_version(&s))
            .unwrap_or_else(|| TARGET_UBUNTU_VERSION.into());

        let (used_ram_mb, total_ram_mb) = fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| parse_meminfo_mb(&s))
            .unwrap_or((256, 4096));

        let mut sockets = Vec::new();
        if let Ok(tcp) = fs::read_to_string("/proc/net/tcp") {
            sockets.extend(parse_proc_net_tcp(&tcp));
        }
        if let Ok(tcp6) = fs::read_to_string("/proc/net/tcp6") {
            sockets.extend(parse_proc_net_tcp6(&tcp6));
        }

        let inotify_max_user_watches = fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);

        let zswap_enabled = fs::read_to_string("/sys/module/zswap/parameters/enabled")
            .ok()
            .map(|s| matches!(s.trim(), "Y" | "1" | "y"))
            .unwrap_or(false);

        let bwrap_available =
            Path::new("/usr/bin/bwrap").exists() || Path::new("/bin/bwrap").exists();
        let rootless_podman_ready =
            Path::new("/usr/bin/podman").exists() && Path::new("/usr/bin/newuidmap").exists();

        let unattended_upgrades_enabled =
            Path::new("/etc/apt/apt.conf.d/51osmund-unattended-upgrades").exists()
                || Path::new("/etc/apt/apt.conf.d/20auto-upgrades").exists();

        let sshd_hardened = Path::new("/etc/ssh/sshd_config.d/99-osmund-headless.conf").exists();

        let firewall_default_deny = Path::new("/etc/nftables.d/99-osmund-headless.nft").exists()
            || Path::new("/etc/ufw/ufw.conf").exists();

        let luks2_enabled = Path::new("/etc/crypttab").exists()
            && fs::read_to_string("/etc/crypttab")
                .map(|c| {
                    c.lines()
                        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                })
                .unwrap_or(false);

        let tailscale_ip = sockets
            .iter()
            .find(|s| crate::network::is_tailscale_ip(&s.address))
            .map(|s| s.address.clone());

        let tailscale_connected =
            tailscale_ip.is_some() || Path::new("/run/tailscale/tailscaled.sock").exists();

        let reboot_required = Path::new("/var/run/reboot-required").exists();
        let reboot_state = RebootState {
            reboot_required,
            pending_since_unix: None,
            reason: if reboot_required {
                fs::read_to_string("/var/run/reboot-required.pkgs")
                    .ok()
                    .map(|s| s.lines().collect::<Vec<_>>().join(", "))
                    .filter(|s| !s.is_empty())
                    .or_else(|| Some("system reboot required".into()))
            } else {
                None
            },
            ..RebootState::default()
        };

        let sleep_targets_masked = Path::new("/etc/systemd/system/sleep.target").exists();
        let oomd_memory_low_mb = if Path::new("/etc/systemd/system/osmund-agent.slice").exists() {
            AGENT_DAEMON_MEMORY_LOW_MB
        } else {
            0
        };

        SystemState {
            hostname,
            os_version,
            arch: std::env::consts::ARCH.into(),
            idle_ram_mb: used_ram_mb,
            total_ram_mb,
            disk_usage_percent: 0,
            installed_packages: Vec::new(),
            listening_sockets: sockets,
            firewall_default_deny,
            tailscale_connected,
            tailscale_ip,
            sshd_hardened,
            luks2_enabled,
            tpm2_clevis_bound: Path::new("/usr/bin/clevis-luks-list").exists(),
            unattended_upgrades_enabled,
            bwrap_available,
            rootless_podman_ready,
            inotify_max_user_watches,
            zswap_enabled,
            sleep_targets_masked,
            oomd_memory_low_mb,
            failed_systemd_units: Vec::new(),
            oom_kill_events: 0,
            active_leases: Vec::new(),
            reboot_state,
            snapshots: Vec::new(),
        }
    }
}

impl SystemInspector for LinuxSystemInspector {
    fn inspect(&self) -> Result<SystemState, String> {
        Ok(Self::inspect_host())
    }
}

/// Parses Linux `/proc/meminfo` and returns `(used_ram_mb, total_ram_mb)`.
pub fn parse_meminfo_mb(content: &str) -> Option<(u64, u64)> {
    let mut total_kb: Option<u64> = None;
    let mut available_kb: Option<u64> = None;

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        }
    }

    let total = total_kb?;
    let avail = available_kb.unwrap_or(total);
    let used_kb = total.saturating_sub(avail);
    Some((used_kb / 1024, total / 1024))
}

/// Parses `VERSION_ID="..."` from `/etc/os-release`.
pub fn parse_os_release_version(content: &str) -> Option<String> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("VERSION_ID=") {
            return Some(rest.trim().trim_matches('"').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_and_os_release() {
        let mem = "\
MemTotal:        8192000 kB
MemFree:         7000000 kB
MemAvailable:    7905280 kB
";
        let (used, total) = parse_meminfo_mb(mem).unwrap();
        assert_eq!(total, 8000);
        assert_eq!(used, 280);

        let os_rel = "\
PRETTY_NAME=\"Ubuntu 26.04 LTS\"
NAME=\"Ubuntu\"
VERSION_ID=\"26.04\"
";
        assert_eq!(parse_os_release_version(os_rel).as_deref(), Some("26.04"));
    }
}
