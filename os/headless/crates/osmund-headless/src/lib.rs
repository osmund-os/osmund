//! `osmund-headless`: minimal agent-only Ubuntu 26.04 LTS OS delta implementing shared traits
//! from `osmund-core`, `osmund-doctor-core`, and `osmund-mcp` with zero GUI/compositor overhead
//! (`<400 MB` idle RAM), untouched Cyber Essentials Plus v3.3.1 controls, Bubblewrap sandboxing,
//! Tailscale-only SSH/MCP networking, deferred-restart self-healing, and deterministic provisioning.

pub mod delta;
pub mod doctor;
pub mod lifecycle;
pub mod mcp;
pub mod network;
pub mod provision;
pub mod sandbox;
pub mod system;

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use osmund_core::{
    AuditFinding, AuditReport, CePlusControl, ControlStatus, HealthSnapshot, OsAdapter, OsKind,
    SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget,
};
use osmund_doctor_core::{DoctorEngine, DoctorFinding, DoctorProbe, Severity};

use crate::delta::{find_forbidden_gui, find_forbidden_telemetry, IDLE_RAM_BUDGET_MB};
use crate::doctor::build_headless_doctor_engine;
use crate::lifecycle::format_snapshot_id;
use crate::mcp::HeadlessMcpServer;
use crate::network::audit_socket_exposure;
use crate::system::{LinuxSystemInspector, SystemInspector, SystemState};

/// Canonical headless OSmund node adapter implementing `OsAdapter`, `SecurityAuditor`,
/// `ThemeTarget`, and `DoctorProbe`.
pub struct HeadlessNode {
    state: SystemState,
    snapshots: Mutex<Vec<SystemSnapshot>>,
}

impl Clone for HeadlessNode {
    fn clone(&self) -> Self {
        let snaps = self
            .snapshots
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| self.state.snapshots.clone());
        Self {
            state: self.state.clone(),
            snapshots: Mutex::new(snaps),
        }
    }
}

impl HeadlessNode {
    /// Creates a compliant baseline `HeadlessNode` with the given hostname and idle RAM (MiB).
    pub fn new(hostname: impl Into<String>, idle_ram_mb: u64) -> Self {
        Self::from_state(SystemState::compliant_default(hostname, idle_ram_mb))
    }

    /// Creates a `HeadlessNode` backed by an explicit observable `SystemState`.
    pub fn from_state(state: SystemState) -> Self {
        let initial_snapshots = state.snapshots.clone();
        Self {
            state,
            snapshots: Mutex::new(initial_snapshots),
        }
    }

    /// Inspects the live host using the supplied `SystemInspector`.
    pub fn inspect_with<I: SystemInspector>(inspector: &I) -> Result<Self, String> {
        Ok(Self::from_state(inspector.inspect()?))
    }

    /// Inspects the live Linux host (`/proc`, `/sys`, `/etc`).
    pub fn from_linux_host() -> Self {
        Self::from_state(LinuxSystemInspector::inspect_host())
    }

    pub fn state(&self) -> &SystemState {
        &self.state
    }

    /// Builds the full `osmund-doctor-core` engine for this headless node.
    pub fn doctor_engine(&self, now_unix: u64, dry_run: bool) -> DoctorEngine {
        build_headless_doctor_engine(self.state.clone(), now_unix, dry_run)
    }

    /// Wraps this node in a local `osmund-mcp` tool server.
    pub fn mcp_server(&self, now_unix: u64) -> HeadlessMcpServer {
        HeadlessMcpServer::new(self.clone(), now_unix)
    }
}

impl OsAdapter for HeadlessNode {
    fn os_kind(&self) -> OsKind {
        OsKind::Headless
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        let telemetry_disabled =
            find_forbidden_telemetry(&self.state.installed_packages).is_empty();
        Ok(HealthSnapshot {
            os: OsKind::Headless,
            hostname: self.state.hostname.clone(),
            idle_ram_mb: self.state.idle_ram_mb,
            telemetry_disabled,
            active_theme_id: "none-headless".into(),
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        let guard = self
            .snapshots
            .lock()
            .map_err(|_| "snapshot list lock poisoned".to_string())?;
        Ok(guard.clone())
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let mut guard = self
            .snapshots
            .lock()
            .map_err(|_| "snapshot list lock poisoned".to_string())?;
        let seq = guard.len() + 1;
        let now_secs = current_unix_secs();
        let snap = SystemSnapshot {
            id: format!("{}-{seq:04}", format_snapshot_id("btrfs", now_secs)),
            created_utc: format!("unix:{now_secs}"),
            description: description.to_string(),
        };
        guard.push(snap.clone());
        Ok(snap)
    }
}

impl ThemeTarget for HeadlessNode {
    fn apply_theme(&self, _palette: &ThemePalette) -> Result<(), String> {
        // Intentional no-op on Headless: zero GUI/compositor surfaces exist.
        Ok(())
    }

    fn current_theme_id(&self) -> Result<String, String> {
        Ok("none-headless".into())
    }
}

impl SecurityAuditor for HeadlessNode {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let exposure = audit_socket_exposure(&self.state.listening_sockets);
        let firewall_finding = if !self.state.firewall_default_deny {
            AuditFinding {
                control: CePlusControl::Firewall,
                status: ControlStatus::Fail,
                evidence: "default-deny inbound firewall (nftables/ufw) is not active".into(),
            }
        } else if exposure.has_public_tcp_exposure() {
            let exposed: Vec<String> = exposure
                .public_tcp_listeners
                .iter()
                .map(|s| format!("{}:{}", s.address, s.port))
                .collect();
            AuditFinding {
                control: CePlusControl::Firewall,
                status: ControlStatus::Fail,
                evidence: format!("public TCP listener(s) exposed: {}", exposed.join(", ")),
            }
        } else if !self.state.tailscale_connected {
            AuditFinding {
                control: CePlusControl::Firewall,
                status: ControlStatus::Warn,
                evidence: "default-deny inbound firewall active; Tailscale interface offline"
                    .into(),
            }
        } else {
            AuditFinding {
                control: CePlusControl::Firewall,
                status: ControlStatus::Pass,
                evidence: format!(
                    "default-deny inbound firewall active; zero public TCP ports; {} Tailscale listener(s)",
                    exposure.tailscale_listeners.len()
                ),
            }
        };

        let disk_finding = if self.state.luks2_enabled {
            let unlock = if self.state.tpm2_clevis_bound {
                "LUKS2 encrypted root with TPM2/Clevis unattended unlock"
            } else {
                "LUKS2 / encrypted root volume active"
            };
            AuditFinding {
                control: CePlusControl::DiskEncryption,
                status: ControlStatus::Pass,
                evidence: unlock.into(),
            }
        } else {
            AuditFinding {
                control: CePlusControl::DiskEncryption,
                status: ControlStatus::Fail,
                evidence: "root volume encryption (LUKS2) not detected".into(),
            }
        };

        let updates_finding = if self.state.unattended_upgrades_enabled {
            AuditFinding {
                control: CePlusControl::SecurityUpdates,
                status: ControlStatus::Pass,
                evidence: "4-hourly unattended-upgrades active with deferred-restart reboot gate"
                    .into(),
            }
        } else {
            AuditFinding {
                control: CePlusControl::SecurityUpdates,
                status: ControlStatus::Fail,
                evidence: "unattended security updates are not enabled".into(),
            }
        };

        let gui_pkgs = find_forbidden_gui(&self.state.installed_packages);
        let telemetry_pkgs = find_forbidden_telemetry(&self.state.installed_packages);
        let zero_telemetry_finding = if gui_pkgs.is_empty() && telemetry_pkgs.is_empty() {
            AuditFinding {
                control: CePlusControl::ZeroTelemetry,
                status: ControlStatus::Pass,
                evidence: "zero GUI/compositor packages and zero telemetry daemons installed"
                    .into(),
            }
        } else {
            let mut violations = Vec::new();
            if !gui_pkgs.is_empty() {
                violations.push(format!("GUI: {}", gui_pkgs.join(", ")));
            }
            if !telemetry_pkgs.is_empty() {
                violations.push(format!("telemetry: {}", telemetry_pkgs.join(", ")));
            }
            AuditFinding {
                control: CePlusControl::ZeroTelemetry,
                status: ControlStatus::Fail,
                evidence: format!("disallowed packages present ({})", violations.join("; ")),
            }
        };

        let sandbox_finding = if !self.state.bwrap_available {
            AuditFinding {
                control: CePlusControl::LeastPrivilegeSandbox,
                status: ControlStatus::Fail,
                evidence: "Bubblewrap (bwrap) not available for unprivileged agent isolation"
                    .into(),
            }
        } else if !self.state.sshd_hardened {
            AuditFinding {
                control: CePlusControl::LeastPrivilegeSandbox,
                status: ControlStatus::Warn,
                evidence: "Bubblewrap active, but hardened Tailscale-only sshd drop-in missing"
                    .into(),
            }
        } else {
            AuditFinding {
                control: CePlusControl::LeastPrivilegeSandbox,
                status: ControlStatus::Pass,
                evidence: "Bubblewrap non-root sandbox, hardened key-only SSH, and systemd isolation active".into(),
            }
        };

        Ok(AuditReport {
            os: OsKind::Headless,
            standard: "Cyber Essentials Plus v3.3.1",
            findings: vec![
                firewall_finding,
                disk_finding,
                updates_finding,
                zero_telemetry_finding,
                sandbox_finding,
            ],
        })
    }
}

impl DoctorProbe for HeadlessNode {
    fn probe_name(&self) -> &'static str {
        "headless-memory-budget"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        if self.state.idle_ram_mb > IDLE_RAM_BUDGET_MB {
            vec![DoctorFinding {
                code: "headless-ram-budget".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Headless idle RAM {} MB exceeds {} MB target",
                    self.state.idle_ram_mb, IDLE_RAM_BUDGET_MB
                ),
                auto_fixable: false,
            }]
        } else {
            Vec::new()
        }
    }
}

/// Returns current UNIX epoch seconds (pure std, zero unsafe).
pub fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_core::OSMUND_ADMIRALTY;
    use osmund_doctor_core::DoctorEngine;

    #[test]
    fn headless_node_implements_all_core_traits() {
        let node = HeadlessNode::new("agent-uk-01", 280);
        assert_eq!(node.os_kind(), OsKind::Headless);

        let report = node.audit_ce_plus().unwrap();
        assert_eq!(report.findings.len(), 5);
        assert!(report.passed());

        assert_eq!(node.current_theme_id().unwrap(), "none-headless");
        assert!(node.apply_theme(&OSMUND_ADMIRALTY).is_ok());

        let snap = node.create_snapshot("pre-upgrade").unwrap();
        assert!(snap.id.starts_with("osmund-btrfs-"));
        assert_eq!(node.list_snapshots().unwrap().len(), 1);

        let mut doc = DoctorEngine::new();
        doc.add_probe(Box::new(HeadlessNode::new("agent-uk-01", 280)));
        assert!(doc.diagnose().is_empty());

        let mut high_ram = DoctorEngine::new();
        high_ram.add_probe(Box::new(HeadlessNode::new("agent-uk-02", 512)));
        assert_eq!(high_ram.diagnose().len(), 1);
    }

    #[test]
    fn ce_plus_audit_fails_on_public_port_or_missing_encryption() {
        let mut st = SystemState::compliant_default("agent-uk-03", 250);
        st.luks2_enabled = false;
        st.listening_sockets.push(network::ListeningSocket {
            protocol: network::SocketProtocol::Tcp,
            address: "0.0.0.0".into(),
            port: 22,
            process: Some("sshd".into()),
        });
        let node = HeadlessNode::from_state(st);
        let report = node.audit_ce_plus().unwrap();
        assert!(!report.passed());
        assert!(report
            .findings
            .iter()
            .any(|f| f.control == CePlusControl::Firewall && f.status == ControlStatus::Fail));
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.control == CePlusControl::DiskEncryption
                    && f.status == ControlStatus::Fail)
        );
    }
}
