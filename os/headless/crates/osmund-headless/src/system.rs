//! Host telemetry inspection (`SystemState`, `LinuxSystemInspector`, `SyntheticSystemInspector`).
//!
//! Uses pure-Rust `/proc`, `/sys`, and `/etc` readers on Linux (plus safe read-only command
//! fallbacks for disk usage, failed systemd units, and APT packages) with a deterministic
//! `SyntheticSystemInspector` for cross-platform tests and dry-run planning.

use std::fs;
use std::path::Path;
use std::process::Command;

use osmund_core::{
    parse_ssh_config_ml_kem, parse_tls_groups_ml_kem, validate_pqc_update_manifest,
    PqcKemAlgorithm, PqcSigAlgorithm, SystemSnapshot,
};

use crate::btrfs::{BootHealthState, FileManifestSnapshotBackend, SnapshotBackend};
use crate::delta::{
    AGENT_DAEMON_MEMORY_LOW_MB, INOTIFY_MAX_USER_WATCHES, REQUIRED_AGENT_PACKAGES,
    TARGET_UBUNTU_VERSION,
};
use crate::lifecycle::{ActiveAgentLease, LeaseStore, RebootState};
use crate::llm::HardwareProfile;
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
    pub cpu_governor: Option<String>,
    pub failed_systemd_units: Vec<String>,
    pub stale_runtime_files: Vec<String>,
    pub oom_kill_events: u32,
    pub active_leases: Vec<ActiveAgentLease>,
    pub reboot_state: RebootState,
    pub boot_health: BootHealthState,
    pub hardware_profile: HardwareProfile,
    pub snapshots: Vec<SystemSnapshot>,
    /// Active TLS 1.3 ML-KEM group parsed from `/etc/ssl/osmund-pqc.cnf` via `osmund_core::pqc`.
    pub tls_pqc_kem: Option<PqcKemAlgorithm>,
    /// Active OpenSSH ML-KEM KEX parsed from `/etc/ssh/sshd_config.d/99-osmund-headless.conf`.
    pub ssh_pqc_kem: Option<PqcKemAlgorithm>,
    /// Verified FIPS 204/205 update-manifest signature algorithm parsed via `osmund_core::pqc`.
    pub update_pqc_sig: Option<PqcSigAlgorithm>,
    /// Whether `/etc/profile.d/99-osmund-console-hardening.sh` enforces umask 027 + PQC env.
    pub console_hardening_active: bool,
    /// Active outbound SSH client ML-KEM KEX parsed from `/etc/ssh/ssh_config.d/99-osmund-pqc.conf`.
    pub ssh_client_pqc_kem: Option<PqcKemAlgorithm>,
    /// Whether `/etc/security/faillock.conf` enforces PAM brute-force lockout (`deny <= 5`).
    pub pam_faillock_enabled: bool,
    /// Whether EFI Secure Boot is active on this host (`/sys/firmware/efi/efivars/SecureBoot-*`).
    pub secure_boot_enabled: bool,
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
            cpu_governor: Some("performance".into()),
            failed_systemd_units: Vec::new(),
            stale_runtime_files: Vec::new(),
            oom_kill_events: 0,
            active_leases: Vec::new(),
            reboot_state: RebootState::default(),
            boot_health: BootHealthState::default(),
            hardware_profile: HardwareProfile {
                gpu_name: None,
                vram_mb: 0,
                total_ram_mb: 8_192,
                nvme_free_mb: 65_536,
                tailscale_rpc_peers: Vec::new(),
            },
            snapshots: Vec::new(),
            tls_pqc_kem: Some(PqcKemAlgorithm::MlKem768X25519),
            ssh_pqc_kem: Some(PqcKemAlgorithm::MlKem768X25519),
            update_pqc_sig: Some(PqcSigAlgorithm::MlDsa65),
            console_hardening_active: true,
            ssh_client_pqc_kem: Some(PqcKemAlgorithm::MlKem768X25519),
            pam_faillock_enabled: true,
            secure_boot_enabled: true,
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

/// Live read-only Linux host inspector reading `/proc`, `/sys`, `/etc`, and safe host commands
/// with zero `unsafe` and graceful degradation on non-Linux or restricted containers.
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

        let cpu_governor =
            fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

        let bwrap_available =
            Path::new("/usr/bin/bwrap").exists() || Path::new("/bin/bwrap").exists();
        let rootless_podman_ready =
            Path::new("/usr/bin/podman").exists() && Path::new("/usr/bin/newuidmap").exists();

        let unattended_upgrades_enabled =
            Path::new("/etc/apt/apt.conf.d/51osmund-unattended-upgrades").exists()
                || Path::new("/etc/apt/apt.conf.d/20auto-upgrades").exists();

        let sshd_conf_text = fs::read_to_string("/etc/ssh/sshd_config.d/99-osmund-headless.conf")
            .ok()
            .or_else(|| fs::read_to_string("/etc/ssh/sshd_config").ok());
        let sshd_hardened = Path::new("/etc/ssh/sshd_config.d/99-osmund-headless.conf").exists();
        let ssh_pqc_kem = sshd_conf_text.as_deref().and_then(parse_ssh_config_ml_kem);

        let tls_pqc_kem = fs::read_to_string("/etc/ssl/osmund-pqc.cnf")
            .ok()
            .and_then(|c| parse_openssl_pqc_cnf(&c));

        let console_hardening_active =
            fs::read_to_string("/etc/profile.d/99-osmund-console-hardening.sh")
                .ok()
                .map(|c| inspect_console_hardening_profile(&c))
                .unwrap_or(false);

        let ssh_client_pqc_kem = fs::read_to_string("/etc/ssh/ssh_config.d/99-osmund-pqc.conf")
            .ok()
            .or_else(|| fs::read_to_string("/etc/ssh/ssh_config").ok())
            .as_deref()
            .and_then(parse_ssh_config_ml_kem);

        let pam_faillock_enabled = fs::read_to_string("/etc/security/faillock.conf")
            .ok()
            .map(|c| parse_pam_faillock_conf(&c))
            .unwrap_or(false);

        let secure_boot_enabled = probe_efi_secure_boot();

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

        let (disk_usage_percent, nvme_free_mb) = probe_root_df().unwrap_or((0, 0));
        let failed_systemd_units = probe_failed_systemd_units();
        let installed_packages = probe_dpkg_packages();

        let state_dir = std::env::var("OSMUND_HEADLESS_STATE_DIR")
            .unwrap_or_else(|_| "/var/lib/osmund-headless".into());
        let update_pqc_sig = fs::read_to_string("/etc/osmund/update-manifest.pqc")
            .ok()
            .or_else(|| fs::read_to_string(Path::new(&state_dir).join("update-manifest.pqc")).ok())
            .and_then(|m| validate_pqc_update_manifest(&m).ok());
        let now_unix = crate::current_unix_secs();
        let active_leases = LeaseStore::new(&state_dir)
            .list_active(now_unix)
            .unwrap_or_default();
        let snapshots = FileManifestSnapshotBackend::new(&state_dir)
            .list_snapshots()
            .unwrap_or_default();

        let boot_health = BootHealthState {
            boot_verified: failed_systemd_units.is_empty(),
            last_good_snapshot: snapshots.last().map(|s| s.id.clone()),
            active_snapshot: snapshots.last().map(|s| s.id.clone()),
            ..BootHealthState::default()
        };

        SystemState {
            hostname,
            os_version,
            arch: std::env::consts::ARCH.into(),
            idle_ram_mb: used_ram_mb,
            total_ram_mb,
            disk_usage_percent,
            installed_packages,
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
            cpu_governor,
            failed_systemd_units,
            stale_runtime_files: Vec::new(),
            oom_kill_events: 0,
            active_leases,
            reboot_state,
            boot_health,
            hardware_profile: HardwareProfile {
                gpu_name: None,
                vram_mb: 0,
                total_ram_mb,
                nvme_free_mb,
                tailscale_rpc_peers: Vec::new(),
            },
            snapshots,
            tls_pqc_kem,
            ssh_pqc_kem,
            update_pqc_sig,
            console_hardening_active,
            ssh_client_pqc_kem,
            pam_faillock_enabled,
            secure_boot_enabled,
        }
    }
}

/// Probes Linux EFI Secure Boot state from `/sys/firmware/efi/efivars/SecureBoot-*`
/// (5th byte == 1 indicates Secure Boot enabled). Returns `false` on non-EFI or non-Linux hosts.
pub fn probe_efi_secure_boot() -> bool {
    let path = "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";
    fs::read(path)
        .ok()
        .and_then(|bytes| bytes.get(4).copied())
        .is_some_and(|v| v == 1)
}

/// Parses `/etc/security/faillock.conf` (ignoring `#` comments) and returns `true` when
/// brute-force lockout is enforced (`deny` in `1..=5` and `unlock_time` is `0` or `>= 600`).
pub fn parse_pam_faillock_conf(content: &str) -> bool {
    let mut deny: Option<u32> = None;
    let mut unlock_time: Option<u32> = None;
    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_lowercase().as_str() {
            "deny" => {
                deny = v.trim().parse::<u32>().ok();
            }
            "unlock_time" => {
                unlock_time = v.trim().parse::<u32>().ok();
            }
            _ => {}
        }
    }
    matches!(deny, Some(1..=5)) && matches!(unlock_time, Some(0) | Some(600..))
}

/// Extracts the OpenSSL `Groups = ...` directive from `/etc/ssl/osmund-pqc.cnf` (ignoring `#`
/// comments) and delegates PQC priority verification to `osmund_core::parse_tls_groups_ml_kem`.
pub fn parse_openssl_pqc_cnf(content: &str) -> Option<PqcKemAlgorithm> {
    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("Groups") {
            if let Some(kem) = parse_tls_groups_ml_kem(val.trim()) {
                return Some(kem);
            }
        }
    }
    None
}

/// Verifies that a console hardening profile script sets restrictive `umask 027` and exports
/// `OSMUND_PQC_TLS_GROUPS` with an ML-KEM-first TLS group list.
pub fn inspect_console_hardening_profile(content: &str) -> bool {
    let mut has_umask_027 = false;
    let mut has_pqc_groups = false;
    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "umask 027" {
            has_umask_027 = true;
        }
        if let Some(rest) = line.strip_prefix("export OSMUND_PQC_TLS_GROUPS=") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            let groups = unquoted
                .strip_prefix("${OSMUND_PQC_TLS_GROUPS:-")
                .and_then(|s| s.strip_suffix('}'))
                .unwrap_or(unquoted);
            if parse_tls_groups_ml_kem(groups).is_some() {
                has_pqc_groups = true;
            }
        }
    }
    has_umask_027 && has_pqc_groups
}

impl SystemInspector for LinuxSystemInspector {
    fn inspect(&self) -> Result<SystemState, String> {
        Ok(Self::inspect_host())
    }
}

fn probe_root_df() -> Option<(u8, u64)> {
    let out = Command::new("df").args(["-P", "-B1M", "/"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_df_root_line(&String::from_utf8_lossy(&out.stdout))
}

fn probe_failed_systemd_units() -> Vec<String> {
    let Ok(out) = Command::new("systemctl")
        .args(["--failed", "--no-legend", "--plain", "--no-pager"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_failed_units(&String::from_utf8_lossy(&out.stdout))
}

fn probe_dpkg_packages() -> Vec<String> {
    let Ok(out) = Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\n"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Parses `df -P -B1M /` output and returns `(used_percent, available_mb)`.
pub fn parse_df_root_line(content: &str) -> Option<(u8, u64)> {
    let line = content.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 5 {
        return None;
    }
    let avail_mb = cols[3].parse::<u64>().ok()?;
    let pct = cols[4].trim_end_matches('%').parse::<u8>().ok()?;
    Some((pct, avail_mb))
}

/// Parses `systemctl --failed --no-legend --plain --no-pager` output into unit names.
pub fn parse_failed_units(content: &str) -> Vec<String> {
    content
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|u| u.ends_with(".service") || u.ends_with(".timer") || u.ends_with(".socket"))
        .map(str::to_string)
        .collect()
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
    fn parses_meminfo_os_release_df_and_failed_units() {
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

        let df = "\
Filesystem     1M-blocks  Used Available Capacity Mounted on
/dev/nvme0n1p2    100000 32000     68000      32% /
";
        assert_eq!(parse_df_root_line(df), Some((32, 68000)));

        let failed = "\
osmund-headless-mcp.service loaded failed failed OSmund Headless MCP
tailscaled.service          loaded failed failed Tailscale node agent
";
        assert_eq!(
            parse_failed_units(failed),
            vec!["osmund-headless-mcp.service", "tailscaled.service"]
        );
    }

    #[test]
    fn parses_openssl_pqc_cnf_and_console_hardening_profile() {
        let good_cnf = "\
[system_default_sect]
MinProtocol = TLSv1.3
Groups = X25519MLKEM768:SecP256r1MLKEM768:X25519:P-256
";
        assert_eq!(
            parse_openssl_pqc_cnf(good_cnf),
            Some(PqcKemAlgorithm::MlKem768X25519)
        );

        let classical_cnf = "\
[system_default_sect]
Groups = X25519:X25519MLKEM768
";
        assert_eq!(parse_openssl_pqc_cnf(classical_cnf), None);

        let good_profile = "\
umask 027
export OSMUND_PQC_TLS_GROUPS=\"${OSMUND_PQC_TLS_GROUPS:-X25519MLKEM768:X25519}\"
";
        assert!(inspect_console_hardening_profile(good_profile));

        let missing_umask = "export OSMUND_PQC_TLS_GROUPS=\"X25519MLKEM768:X25519\"\n";
        assert!(!inspect_console_hardening_profile(missing_umask));

        let good_faillock = "# PAM lockout\ndeny = 5\nunlock_time = 900\neven_deny_root\n";
        assert!(parse_pam_faillock_conf(good_faillock));

        let perm_lockout = "deny = 3\nunlock_time = 0\n";
        assert!(parse_pam_faillock_conf(perm_lockout));

        let weak_deny = "deny = 20\nunlock_time = 900\n";
        assert!(!parse_pam_faillock_conf(weak_deny));

        let short_unlock = "deny = 5\nunlock_time = 30\n";
        assert!(!parse_pam_faillock_conf(short_unlock));
    }
}
