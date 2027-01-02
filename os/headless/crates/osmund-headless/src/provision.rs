//! Deterministic single-command provisioner & bare-metal Ubuntu 26.04 LTS autoinstall generator.
//!
//! Renders complete, reproducible configuration bundles for both:
//! - Rented cloud VPS / GPU nodes (`amd64` / `arm64`)
//! - Spare bare-metal PCs (Ubuntu 26.04 LTS `autoinstall` `user-data` with LUKS2 + Btrfs subvolumes
//!   + GRUB boot auto-rollback + optional TPM2/Clevis unattended unlock)
//! - Optional 0%-idle RTD3 socket-activated `osmund-llm` router & Tailscale-only RPC worker
//!
//! Secrets (such as Tailscale auth keys) are NEVER embedded in rendered configuration files;
//! only environment-variable / runtime file references are emitted.

use std::fs;
use std::path::{Path, PathBuf};

use crate::btrfs::{
    render_boot_health_service, render_grub_rollback_hook, BTRFS_MOUNT_OPTS,
    CANONICAL_BTRFS_SUBVOLUMES, DEFAULT_MAX_BOOT_ATTEMPTS,
};
use crate::delta::{
    AGENT_DAEMON_MEMORY_LOW_MB, FORBIDDEN_GUI_PACKAGES, FORBIDDEN_TELEMETRY_PACKAGES,
    INOTIFY_MAX_USER_INSTANCES, INOTIFY_MAX_USER_WATCHES, JOURNALD_MAX_DISK_MB,
    JOURNALD_MAX_RAM_MB, OPTIONAL_BARE_METAL_PACKAGES, REQUIRED_AGENT_PACKAGES,
    SECURITY_UPDATE_INTERVAL_HOURS,
};
use crate::llm::{render_llm_rtd3_units, LlmServiceConfig};
use crate::network::{
    is_safe_posix_username, is_tailscale_ip, render_nftables_rules, render_sshd_config,
    NetworkPolicy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    CloudVps,
    BareMetal,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::CloudVps => "vps",
            TargetKind::BareMetal => "bare-metal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuArch {
    Amd64,
    Arm64,
}

impl CpuArch {
    pub fn as_str(self) -> &'static str {
        match self {
            CpuArch::Amd64 => "amd64",
            CpuArch::Arm64 => "arm64",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskEncryptionMode {
    Luks2Passphrase,
    Luks2Tpm2Clevis,
    CloudEncryptedRoot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionConfig {
    pub target: TargetKind,
    pub arch: CpuArch,
    pub hostname: String,
    pub admin_user: String,
    pub agent_user: String,
    pub ssh_public_keys: Vec<String>,
    pub tailscale_ipv4: Option<String>,
    pub tailscale_ipv6: Option<String>,
    pub tailscale_authkey_env_var: String,
    pub disk_encryption: DiskEncryptionMode,
    pub enable_local_llm_router: bool,
    pub reboot_sla_hours: u32,
}

impl ProvisionConfig {
    pub fn new_vps(
        hostname: impl Into<String>,
        admin_user: impl Into<String>,
        ssh_public_key: impl Into<String>,
        tailscale_ipv4: impl Into<String>,
    ) -> Self {
        Self {
            target: TargetKind::CloudVps,
            arch: CpuArch::Amd64,
            hostname: hostname.into(),
            admin_user: admin_user.into(),
            agent_user: "osmund-agent".into(),
            ssh_public_keys: vec![ssh_public_key.into()],
            tailscale_ipv4: Some(tailscale_ipv4.into()),
            tailscale_ipv6: None,
            tailscale_authkey_env_var: "OSMUND_TS_AUTHKEY".into(),
            disk_encryption: DiskEncryptionMode::CloudEncryptedRoot,
            enable_local_llm_router: false,
            reboot_sla_hours: 24,
        }
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if !is_valid_hostname(&self.hostname) {
            errors.push(format!(
                "invalid RFC-1123 hostname '{}': use lowercase [a-z0-9-] (1..=63 chars)",
                self.hostname
            ));
        }
        if self.admin_user == "root" || !is_safe_posix_username(&self.admin_user) {
            errors.push(format!(
                "admin_user '{}' must be a valid non-root POSIX username",
                self.admin_user
            ));
        }
        if self.agent_user == "root" || !is_safe_posix_username(&self.agent_user) {
            errors.push(format!(
                "agent_user '{}' must be a valid non-root POSIX username",
                self.agent_user
            ));
        }
        if self.ssh_public_keys.is_empty() {
            errors.push("at least one SSH public key is required".into());
        }
        for key in &self.ssh_public_keys {
            if let Err(msg) = validate_ssh_public_key(key) {
                errors.push(msg);
            }
        }
        if self.tailscale_ipv4.is_none() && self.tailscale_ipv6.is_none() {
            errors.push(
                "at least one Tailscale IP (IPv4 100.64.0.0/10 or IPv6 fd7a:115c:a1e0::/48) is required to bind SSH safely".into(),
            );
        }
        if let Some(v4) = &self.tailscale_ipv4 {
            if !is_tailscale_ip(v4) {
                errors.push(format!(
                    "tailscale_ipv4 '{v4}' is not a valid Tailscale CGNAT address"
                ));
            }
        }
        if let Some(v6) = &self.tailscale_ipv6 {
            if !is_tailscale_ip(v6) {
                errors.push(format!(
                    "tailscale_ipv6 '{v6}' is not a valid Tailscale ULA address"
                ));
            }
        }
        if looks_like_embedded_secret(&self.tailscale_authkey_env_var) {
            errors.push(
                "tailscale_authkey_env_var must be an env-var name (e.g. OSMUND_TS_AUTHKEY), never an actual tskey- secret".into(),
            );
        }
        if self.reboot_sla_hours == 0 || self.reboot_sla_hours > 168 {
            errors.push("reboot_sla_hours must be between 1 and 168 hours".into());
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFile {
    pub relative_path: String,
    pub mode: u32,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionBundle {
    pub files: Vec<RenderedFile>,
    pub autoinstall_user_data: Option<String>,
}

/// Renders `/etc/motd` — offline, zero-telemetry OSmund Headless SSH login banner
/// featuring the OSmund Ring + Scarlet Arc emblem and canonical `osmund.uk` links.
pub fn render_osmund_motd(hostname: &str) -> String {
    format!(
        "\n\
  (O)  OSmund Headless — Ubuntu 26.04 LTS Agent OS ({hostname})\n\
   `\\  No ads. No telemetry. Local AI. Built for you. Approved for work.\n\
       Default-Deny Firewall · Tailscale-Only SSH · Bubblewrap · Btrfs Auto-Rollback\n\
       https://osmund.uk · https://github.com/osmund-os/osmund\n\
       Run: osmund-headless status | audit | doctor\n\n"
    )
}

/// Renders `/etc/osmund/headless.conf` canonical runtime configuration.
pub fn render_osmund_headless_conf(cfg: &ProvisionConfig) -> String {
    format!(
        "# Managed by OSmund Headless — https://osmund.uk\n\
OSMUND_HOSTNAME={}\n\
OSMUND_TARGET={}\n\
OSMUND_ARCH={}\n\
OSMUND_AGENT_USER={}\n\
OSMUND_STATE_DIR=/var/lib/osmund-headless\n\
OSMUND_RUNTIME_DIR=/run/osmund\n\
OSMUND_SHARE_DIR=/usr/share/osmund/headless\n\
OSMUND_REBOOT_SLA_HOURS={}\n\
OSMUND_LOCAL_LLM_ROUTER={}\n\
OS_TELEMETRY=0\n",
        cfg.hostname,
        cfg.target.as_str(),
        cfg.arch.as_str(),
        cfg.agent_user,
        cfg.reboot_sla_hours,
        cfg.enable_local_llm_router
    )
}

/// Renders `/etc/apt/preferences.d/99-osmund-no-telemetry` pinning all forbidden GUI/compositor
/// and telemetry packages to `-1` so APT upgrades can never accidentally pull them back in.
pub fn render_apt_zero_telemetry_pins() -> String {
    let mut out = String::with_capacity(1400);
    out.push_str(
        "# Managed by OSmund Headless — Cyber Essentials Plus v3.3.1 zero-GUI & zero-telemetry APT pins\n",
    );
    for pkg in FORBIDDEN_GUI_PACKAGES
        .iter()
        .chain(FORBIDDEN_TELEMETRY_PACKAGES.iter())
    {
        out.push_str("\nPackage: ");
        out.push_str(pkg);
        out.push_str("\nPin: release *\nPin-Priority: -1\n");
    }
    out
}

/// Renders `/etc/systemd/system/osmund-headless-tuning.service` enforcing performance CPU governor
/// and kernel `zswap` (`zstd` + `zsmalloc`) on every boot without requiring root agents.
pub fn render_boot_tuning_service() -> String {
    "# Managed by OSmund Headless — performance CPU governor & zswap boot tuning\n\
[Unit]\n\
Description=OSmund Headless Kernel Zswap & Performance Governor Tuning\n\
After=local-fs.target\n\
\n\
[Service]\n\
Type=oneshot\n\
RemainAfterExit=yes\n\
ExecStart=/bin/sh -c 'if [ -w /sys/module/zswap/parameters/enabled ]; then echo Y > /sys/module/zswap/parameters/enabled; [ -w /sys/module/zswap/parameters/compressor ] && echo zstd > /sys/module/zswap/parameters/compressor || true; [ -w /sys/module/zswap/parameters/zpool ] && echo zsmalloc > /sys/module/zswap/parameters/zpool || true; fi; for g in /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor; do [ -w \"$g\" ] && echo performance > \"$g\" || true; done'\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n"
        .to_string()
}

/// Renders the full deterministic Ubuntu 26.04 LTS OSmund Headless configuration bundle.
pub fn render_provision_bundle(cfg: &ProvisionConfig) -> Result<ProvisionBundle, Vec<String>> {
    cfg.validate()?;

    let net_policy = NetworkPolicy {
        tailscale_ipv4: cfg.tailscale_ipv4.clone(),
        tailscale_ipv6: cfg.tailscale_ipv6.clone(),
        ..NetworkPolicy::default()
    };
    let sshd_conf = render_sshd_config(&net_policy, &cfg.admin_user).map_err(|e| vec![e])?;
    let nft_rules = render_nftables_rules(&net_policy);

    let sysctl_conf = format!(
        "# Managed by OSmund Headless — zero-friction agent kernel tuning + console hardening\n\
fs.inotify.max_user_watches = {INOTIFY_MAX_USER_WATCHES}\n\
fs.inotify.max_user_instances = {INOTIFY_MAX_USER_INSTANCES}\n\
vm.swappiness = 15\n\
kernel.unprivileged_userns_clone = 1\n\
kernel.kptr_restrict = 2\n\
kernel.dmesg_restrict = 1\n\
kernel.yama.ptrace_scope = 2\n\
fs.protected_fifos = 2\n\
fs.protected_regular = 2\n\
net.ipv4.conf.all.rp_filter = 1\n\
net.ipv4.conf.default.rp_filter = 1\n\
net.ipv4.tcp_syncookies = 1\n\
net.ipv4.conf.all.accept_redirects = 0\n\
net.ipv6.conf.all.accept_redirects = 0\n"
    );

    let agent_slice = format!(
        "# Managed by OSmund Headless — protects agent daemon under systemd-oomd pressure\n\
[Unit]\n\
Description=OSmund Headless Agent Workload Slice\n\
Before=slices.target\n\
\n\
[Slice]\n\
MemoryAccounting=yes\n\
CPUAccounting=yes\n\
TasksAccounting=yes\n\
MemoryLow={AGENT_DAEMON_MEMORY_LOW_MB}M\n\
ManagedOOMMemoryPressure=auto\n"
    );

    let mcp_service = format!(
        "# Managed by OSmund Headless — local hardened MCP & Doctor daemon\n\
[Unit]\n\
Description=OSmund Headless Local MCP & Doctor Service\n\
After=network-online.target tailscaled.service\n\
Wants=tailscaled.service\n\
\n\
[Service]\n\
Type=simple\n\
User={agent_user}\n\
Group={agent_user}\n\
Slice=osmund-agent.slice\n\
RuntimeDirectory=osmund osmund-agents\n\
RuntimeDirectoryMode=0750\n\
StateDirectory=osmund-headless\n\
StateDirectoryMode=0750\n\
ExecStart=/usr/local/bin/osmund-headless mcp --unix-socket /run/osmund/mcp.sock\n\
Restart=on-failure\n\
RestartSec=3s\n\
Environment=OS_TELEMETRY=0\n\
NoNewPrivileges=yes\n\
ProtectSystem=strict\n\
ProtectHome=read-only\n\
PrivateTmp=yes\n\
ProtectKernelTunables=yes\n\
ProtectKernelModules=yes\n\
ProtectControlGroups=yes\n\
RestrictAddressFamilies=AF_UNIX\n\
RestrictSUIDSGID=yes\n\
LockPersonality=yes\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
        agent_user = cfg.agent_user
    );

    let deferred_reboot_timer = format!(
        "# Managed by OSmund Headless — 4-hourly security update & deferred reboot gate\n\
[Unit]\n\
Description=OSmund Headless Deferred Security Update & Reboot Timer\n\
\n\
[Timer]\n\
OnBootSec=15min\n\
OnUnitActiveSec={SECURITY_UPDATE_INTERVAL_HOURS}h\n\
RandomizedDelaySec=10min\n\
Persistent=true\n\
\n\
[Install]\n\
WantedBy=timers.target\n"
    );

    let deferred_reboot_service = format!(
        "[Unit]\n\
Description=OSmund Headless Deferred Security Reboot Gate (SLA {}h)\n\
\n\
[Service]\n\
Type=oneshot\n\
ExecStart=/usr/local/bin/osmund-headless reboot-gate --execute\n\
Environment=OSMUND_REBOOT_SLA_HOURS={}\n\
NoNewPrivileges=yes\n\
PrivateTmp=yes\n",
        cfg.reboot_sla_hours, cfg.reboot_sla_hours
    );

    let unattended_upgrades = "\
// Managed by OSmund Headless — Ubuntu 26.04 LTS security updates with deferred reboot gate.
APT::Periodic::Update-Package-Lists \"1\";
APT::Periodic::Unattended-Upgrade \"1\";
APT::Periodic::AutocleanInterval \"7\";
Unattended-Upgrade::Allowed-Origins {
    \"${distro_id}:${distro_codename}-security\";
    \"${distro_id}ESMApps:${distro_codename}-apps-security\";
    \"${distro_id}ESM:${distro_codename}-infra-security\";
};
Unattended-Upgrade::Remove-Unused-Dependencies \"true\";
// Reboots are gated by osmund-deferred-reboot.timer so active agents are never killed mid-run.
Unattended-Upgrade::Automatic-Reboot \"false\";
"
    .to_string();

    let mut files = vec![
        RenderedFile {
            relative_path: "etc/sysctl.d/99-osmund-headless.conf".into(),
            mode: 0o644,
            content: sysctl_conf,
        },
        RenderedFile {
            relative_path: "etc/ssl/osmund-pqc.cnf".into(),
            mode: 0o644,
            content: format!(
                "# Managed by OSmund Headless — Post-Quantum TLS 1.3 (ML-KEM-768 hybrid)\n\
openssl_conf = osmund_pqc_init\n\
\n\
[osmund_pqc_init]\n\
ssl_conf = osmund_ssl_sect\n\
\n\
[osmund_ssl_sect]\n\
system_default = osmund_tls_default\n\
\n\
[osmund_tls_default]\n\
MinProtocol = TLSv1.3\n\
Groups = {}:SecP256r1MLKEM768:X25519:P-256\n",
                osmund_core::PqcKemAlgorithm::MlKem768X25519.tls_group_name()
            ),
        },
        RenderedFile {
            relative_path: "etc/profile.d/99-osmund-console-hardening.sh".into(),
            mode: 0o644,
            content: format!(
                "# Managed by OSmund Headless — base console hardening & PQC defaults\n\
umask 027\n\
TMOUT=900\n\
readonly TMOUT\n\
export TMOUT\n\
export HISTCONTROL=ignorespace:ignoredups\n\
export OS_TELEMETRY=0\n\
export OPENSSL_CONF=\"${{OPENSSL_CONF:-/etc/ssl/osmund-pqc.cnf}}\"\n\
export OSMUND_PQC_TLS_GROUPS=\"${{OSMUND_PQC_TLS_GROUPS:-{tls_group}:SecP256r1MLKEM768:X25519:P-256}}\"\n\
export OSMUND_PQC_SSH_KEX=\"${{OSMUND_PQC_SSH_KEX:-{ssh_kex},sntrup761x25519-sha512@openssh.com}}\"\n",
                tls_group = osmund_core::PqcKemAlgorithm::MlKem768X25519.tls_group_name(),
                ssh_kex = osmund_core::PqcKemAlgorithm::MlKem768X25519.ssh_kex_name(),
            ),
        },
        RenderedFile {
            relative_path: "etc/security/faillock.conf".into(),
            mode: 0o644,
            content: "# Managed by OSmund Headless — PAM brute-force lockout\n\
deny = 5\n\
fail_interval = 900\n\
unlock_time = 900\n\
even_deny_root\n\
audit\n\
silent\n\
local_users_only\n"
                .into(),
        },
        RenderedFile {
            relative_path: "etc/ssh/ssh_config.d/99-osmund-pqc.conf".into(),
            mode: 0o644,
            content: format!(
                "# Managed by OSmund Headless — outbound SSH client PQC KEX enforcement\n\
Host *\n\
    KexAlgorithms {ssh_kex},sntrup761x25519-sha512@openssh.com\n\
    Ciphers chacha20-poly1305@openssh.com,aes256-gcm@openssh.com\n\
    MACs hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com\n",
                ssh_kex = osmund_core::PqcKemAlgorithm::MlKem768X25519.ssh_kex_name(),
            ),
        },
        RenderedFile {
            relative_path: "etc/ssh/sshd_config.d/99-osmund-headless.conf".into(),
            mode: 0o600,
            content: sshd_conf,
        },
        RenderedFile {
            relative_path: "etc/nftables.d/99-osmund-headless.nft".into(),
            mode: 0o600,
            content: nft_rules,
        },
        RenderedFile {
            relative_path: "etc/apt/preferences.d/99-osmund-no-telemetry".into(),
            mode: 0o644,
            content: render_apt_zero_telemetry_pins(),
        },
        RenderedFile {
            relative_path: "etc/apt/apt.conf.d/51osmund-unattended-upgrades".into(),
            mode: 0o644,
            content: unattended_upgrades,
        },
        RenderedFile {
            relative_path: "etc/apt/apt.conf.d/99-osmund-headless-slim".into(),
            mode: 0o644,
            content: "// Managed by OSmund Headless — zero-bloat APT footprint\n\
APT::Install-Recommends \"false\";\n\
APT::Install-Suggests \"false\";\n\
Acquire::Languages \"none\";\n"
                .into(),
        },
        RenderedFile {
            relative_path: "etc/systemd/journald.conf.d/99-osmund-headless.conf".into(),
            mode: 0o644,
            content: format!(
                "# Managed by OSmund Headless — bounded RAM & disk footprint for journald\n\
[Journal]\n\
Storage=persistent\n\
Compress=yes\n\
SystemMaxUse={JOURNALD_MAX_DISK_MB}M\n\
RuntimeMaxUse={JOURNALD_MAX_RAM_MB}M\n\
MaxRetentionSec=14day\n\
ForwardToSyslog=no\n"
            ),
        },
        RenderedFile {
            relative_path:
                "etc/systemd/system/systemd-networkd-wait-online.service.d/10-fast-boot.conf".into(),
            mode: 0o644,
            content: "# Managed by OSmund Headless — prevents 120s boot stalls on unused NICs\n\
[Service]\n\
ExecStart=\n\
ExecStart=/lib/systemd/systemd-networkd-wait-online --any --timeout=5\n"
                .into(),
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-agent.slice".into(),
            mode: 0o644,
            content: agent_slice,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-headless-tuning.service".into(),
            mode: 0o644,
            content: render_boot_tuning_service(),
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-headless-mcp.service".into(),
            mode: 0o644,
            content: mcp_service,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-deferred-reboot.timer".into(),
            mode: 0o644,
            content: deferred_reboot_timer,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-deferred-reboot.service".into(),
            mode: 0o644,
            content: deferred_reboot_service,
        },
        RenderedFile {
            relative_path: "etc/systemd/system/osmund-boot-health.service".into(),
            mode: 0o644,
            content: render_boot_health_service(),
        },
        RenderedFile {
            relative_path: "etc/grub.d/41_osmund_headless_snapshots".into(),
            mode: 0o755,
            content: render_grub_rollback_hook(DEFAULT_MAX_BOOT_ATTEMPTS),
        },
        RenderedFile {
            relative_path: "etc/osmund/headless.conf".into(),
            mode: 0o644,
            content: render_osmund_headless_conf(cfg),
        },
        RenderedFile {
            relative_path: "etc/motd".into(),
            mode: 0o644,
            content: render_osmund_motd(&cfg.hostname),
        },
    ];

    if cfg.enable_local_llm_router {
        let llm_cfg = LlmServiceConfig {
            agent_user: cfg.agent_user.clone(),
            rpc_worker_tailscale_ip: cfg.tailscale_ipv4.clone(),
            ..LlmServiceConfig::default()
        };
        let llm_units = render_llm_rtd3_units(&llm_cfg).map_err(|e| vec![e])?;
        files.extend(llm_units);
    }

    let autoinstall_user_data = if cfg.target == TargetKind::BareMetal {
        Some(render_bare_metal_autoinstall_yaml(cfg))
    } else {
        None
    };

    Ok(ProvisionBundle {
        files,
        autoinstall_user_data,
    })
}

/// Renders an unattended Ubuntu 26.04 LTS Server `autoinstall` `user-data` document
/// for spare bare-metal PC USB provisioning (LUKS2 + Btrfs subvolumes + zero GUI + Tailscale/SSH).
pub fn render_bare_metal_autoinstall_yaml(cfg: &ProvisionConfig) -> String {
    let mut pkgs: Vec<&str> = REQUIRED_AGENT_PACKAGES.to_vec();
    if cfg.disk_encryption == DiskEncryptionMode::Luks2Tpm2Clevis {
        pkgs.extend_from_slice(OPTIONAL_BARE_METAL_PACKAGES);
    }
    let pkg_lines: String = pkgs.iter().map(|p| format!("    - {p}\n")).collect();
    let ssh_key_lines: String = cfg
        .ssh_public_keys
        .iter()
        .map(|k| format!("      - \"{}\"\n", k.trim()))
        .collect();
    let purge_list = [FORBIDDEN_GUI_PACKAGES, FORBIDDEN_TELEMETRY_PACKAGES]
        .concat()
        .join(" ");

    let subvol_comment: String = CANONICAL_BTRFS_SUBVOLUMES
        .iter()
        .map(|s| format!("{} -> {}", s.subvolume, s.mountpoint))
        .collect::<Vec<_>>()
        .join(", ");

    let tpm2_late_cmd = if cfg.disk_encryption == DiskEncryptionMode::Luks2Tpm2Clevis {
        "    - curtin in-target --target=/target -- systemctl enable clevis-luks-askpass.path || true\n"
    } else {
        ""
    };

    format!(
        "#cloud-config\n\
# OSmund Headless — Unattended Bare-Metal Ubuntu 26.04 LTS Autoinstall Seed\n\
# Target arch: {arch} | Encryption: {enc:?} | Local LLM router: {llm}\n\
# Btrfs subvolumes ({btrfs_opts}): {subvol_comment}\n\
autoinstall:\n\
  version: 1\n\
  locale: en_GB.UTF-8\n\
  keyboard:\n\
    layout: gb\n\
  identity:\n\
    hostname: {hostname}\n\
    username: {admin_user}\n\
    # Password login is disabled; SSH public key authentication over Tailscale only.\n\
    password: \"!\"\n\
  ssh:\n\
    install-server: true\n\
    allow-pw: false\n\
    authorized-keys:\n\
{ssh_key_lines}\
  storage:\n\
    config:\n\
      - id: disk-primary\n\
        type: disk\n\
        ptable: gpt\n\
        match:\n\
          size: largest\n\
        wipe: superblock-recursive\n\
      - id: part-efi\n\
        type: partition\n\
        device: disk-primary\n\
        size: 512M\n\
        flag: boot\n\
        grub_device: true\n\
      - id: part-boot\n\
        type: partition\n\
        device: disk-primary\n\
        size: 1G\n\
      - id: part-luks\n\
        type: partition\n\
        device: disk-primary\n\
        size: -1\n\
      - id: dm-crypt-root\n\
        type: dm_crypt\n\
        volume: part-luks\n\
        dm_name: osmund_crypt\n\
        key: \"CHANGE_ON_FIRST_BOOT_OR_BIND_TPM2\"\n\
      - id: fs-efi\n\
        type: format\n\
        fstype: fat32\n\
        volume: part-efi\n\
      - id: fs-boot\n\
        type: format\n\
        fstype: ext4\n\
        volume: part-boot\n\
      - id: fs-btrfs-root\n\
        type: format\n\
        fstype: btrfs\n\
        volume: dm-crypt-root\n\
      - id: mount-root\n\
        type: mount\n\
        device: fs-btrfs-root\n\
        path: /\n\
        options: \"subvol=@,{btrfs_opts}\"\n\
      - id: mount-boot\n\
        type: mount\n\
        device: fs-boot\n\
        path: /boot\n\
      - id: mount-efi\n\
        type: mount\n\
        device: fs-efi\n\
        path: /boot/efi\n\
  packages:\n\
{pkg_lines}\
  late-commands:\n\
    - curtin in-target --target=/target -- apt-get purge -y {purge_list} || true\n\
    - curtin in-target --target=/target -- useradd --system --create-home --shell /usr/sbin/nologin {agent_user} || true\n\
    - curtin in-target --target=/target -- systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target\n\
{tpm2_late_cmd}\
    - curtin in-target --target=/target -- bash -c 'echo \"OS_TELEMETRY=0\" >> /etc/environment'\n\
    - curtin in-target --target=/target -- bash -c 'echo \"OSMUND_TS_AUTHKEY_VAR={ts_var}\" >> /etc/default/osmund-headless'\n",
        arch = cfg.arch.as_str(),
        enc = cfg.disk_encryption,
        llm = cfg.enable_local_llm_router,
        btrfs_opts = BTRFS_MOUNT_OPTS,
        subvol_comment = subvol_comment,
        hostname = cfg.hostname,
        admin_user = cfg.admin_user,
        ssh_key_lines = ssh_key_lines,
        pkg_lines = pkg_lines,
        purge_list = purge_list,
        agent_user = cfg.agent_user,
        tpm2_late_cmd = tpm2_late_cmd,
        ts_var = cfg.tailscale_authkey_env_var,
    )
}

/// Writes all rendered files (and optional bare-metal `autoinstall/user-data`) into `output_dir`.
pub fn write_provision_bundle(
    bundle: &ProvisionBundle,
    output_dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut written = Vec::new();
    for file in &bundle.files {
        let dest = output_dir.join(&file.relative_path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create dir '{}': {e}", parent.display()))?;
        }
        fs::write(&dest, &file.content)
            .map_err(|e| format!("failed to write '{}': {e}", dest.display()))?;
        written.push(dest);
    }

    if let Some(yaml) = &bundle.autoinstall_user_data {
        let seed_dir = output_dir.join("autoinstall");
        fs::create_dir_all(&seed_dir)
            .map_err(|e| format!("failed to create '{}': {e}", seed_dir.display()))?;
        let user_data = seed_dir.join("user-data");
        fs::write(&user_data, yaml)
            .map_err(|e| format!("failed to write '{}': {e}", user_data.display()))?;
        let meta_data = seed_dir.join("meta-data");
        fs::write(&meta_data, "instance-id: osmund-headless-baremetal\n")
            .map_err(|e| format!("failed to write '{}': {e}", meta_data.display()))?;
        written.push(user_data);
        written.push(meta_data);
    }

    Ok(written)
}

fn is_valid_hostname(name: &str) -> bool {
    if name.is_empty() || name.len() > 63 {
        return false;
    }
    if name.starts_with('-') || name.ends_with('-') {
        return false;
    }
    name.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn validate_ssh_public_key(key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains('"')
        || trimmed.contains('\\')
        || trimmed.contains('$')
    {
        return Err(
            "SSH public key contains forbidden characters (newlines, quotes, backslash, or $)"
                .into(),
        );
    }
    if trimmed.contains("PRIVATE KEY") {
        return Err("refusing SSH private key; supply a public key only".into());
    }
    let valid_prefix = trimmed.starts_with("ssh-ed25519 ")
        || trimmed.starts_with("sk-ssh-ed25519@openssh.com ")
        || trimmed.starts_with("ecdsa-sha2-")
        || trimmed.starts_with("ssh-rsa ");
    if !valid_prefix {
        return Err(format!(
            "unsupported or malformed SSH public key prefix: '{trimmed}'"
        ));
    }
    Ok(())
}

fn looks_like_embedded_secret(val: &str) -> bool {
    let lower = val.to_ascii_lowercase();
    lower.starts_with("tskey-")
        || lower.starts_with("ghp_")
        || lower.starts_with("gho_")
        || lower.starts_with("sk-")
        || val.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_complete_vps_llm_and_bare_metal_bundles() {
        let mut vps = ProvisionConfig::new_vps(
            "agent-lon-01",
            "jordan",
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKeyExample jordan@osmund",
            "100.64.10.2",
        );
        let bundle = render_provision_bundle(&vps).unwrap();
        assert_eq!(bundle.files.len(), 21);
        assert!(bundle.autoinstall_user_data.is_none());
        // Verify every rendered PQC & console hardening file parses cleanly through system/core validators
        let pqc_cnf = bundle
            .files
            .iter()
            .find(|f| f.relative_path == "etc/ssl/osmund-pqc.cnf")
            .unwrap();
        assert_eq!(
            crate::system::parse_openssl_pqc_cnf(&pqc_cnf.content),
            Some(osmund_core::PqcKemAlgorithm::MlKem768X25519)
        );
        let sshd_cnf = bundle
            .files
            .iter()
            .find(|f| f.relative_path == "etc/ssh/sshd_config.d/99-osmund-headless.conf")
            .unwrap();
        assert_eq!(
            osmund_core::parse_ssh_config_ml_kem(&sshd_cnf.content),
            Some(osmund_core::PqcKemAlgorithm::MlKem768X25519)
        );
        let ssh_client_cnf = bundle
            .files
            .iter()
            .find(|f| f.relative_path == "etc/ssh/ssh_config.d/99-osmund-pqc.conf")
            .unwrap();
        assert_eq!(
            osmund_core::parse_ssh_config_ml_kem(&ssh_client_cnf.content),
            Some(osmund_core::PqcKemAlgorithm::MlKem768X25519)
        );
        let console_prof = bundle
            .files
            .iter()
            .find(|f| f.relative_path == "etc/profile.d/99-osmund-console-hardening.sh")
            .unwrap();
        assert!(crate::system::inspect_console_hardening_profile(
            &console_prof.content
        ));
        let faillock = bundle
            .files
            .iter()
            .find(|f| f.relative_path == "etc/security/faillock.conf")
            .unwrap();
        assert!(crate::system::parse_pam_faillock_conf(&faillock.content));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/osmund/headless.conf"));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/motd" && f.content.contains("https://osmund.uk")));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/apt/preferences.d/99-osmund-no-telemetry"));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/apt/apt.conf.d/99-osmund-headless-slim"));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/systemd/journald.conf.d/99-osmund-headless.conf"));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/grub.d/41_osmund_headless_snapshots"));
        assert!(bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/systemd/system/osmund-boot-health.service"));

        // Enabling local LLM router adds 4 RTD3 0%-idle + Tailscale RPC systemd units
        vps.enable_local_llm_router = true;
        let llm_bundle = render_provision_bundle(&vps).unwrap();
        assert_eq!(llm_bundle.files.len(), 25);
        assert!(llm_bundle
            .files
            .iter()
            .any(|f| f.relative_path == "etc/systemd/system/osmund-llm-proxy.socket"));

        let mut bare = vps.clone();
        bare.target = TargetKind::BareMetal;
        bare.disk_encryption = DiskEncryptionMode::Luks2Tpm2Clevis;
        let bare_bundle = render_provision_bundle(&bare).unwrap();
        let yaml = bare_bundle.autoinstall_user_data.unwrap();
        assert!(yaml.contains("#cloud-config"));
        assert!(yaml.contains("fstype: btrfs"));
        assert!(yaml.contains("type: dm_crypt"));
        assert!(yaml.contains("clevis-tpm2"));
        assert!(yaml.contains("hostname: agent-lon-01"));
    }

    #[test]
    fn rejects_embedded_secrets_root_user_and_private_keys() {
        let mut cfg = ProvisionConfig::new_vps(
            "INVALID_HOST",
            "root",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "192.168.1.5",
        );
        cfg.tailscale_authkey_env_var = "tskey-auth-k12345".into();
        let errs = cfg.validate().unwrap_err();
        assert!(errs.len() >= 5);
    }
}
